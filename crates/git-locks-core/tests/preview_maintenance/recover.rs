//! Offline recovery rehearsals against the preview and Bash reference.

use std::fs;

use super::{BOTH, Fixture, Program, populated, same};

/// The preview must refuse before store selection when the operator does not
/// assert quiescence, leaving any store and the backup path untouched.
#[test]
fn recover_without_offline_touches_neither_store_nor_backup() {
    for populated_store in [true, false] {
        let fixture = Fixture::new(false);
        if populated_store {
            populated(&fixture);
        }
        let before = populated_store.then(|| fixture.stored());
        let backup = fixture.root.join("backup");
        let run = fixture.run(
            Program::Preview,
            &["recover", "--backup", backup.to_str().expect("UTF-8")],
            &[],
        );
        assert_eq!(
            (run.exit, run.reason().as_str()),
            (Some(2), "usage"),
            "{run:?}"
        );
        assert!(run.stdout.is_empty(), "{run:?}");
        assert!(
            run.stderr.contains("recovery requires stopped clients"),
            "{run:?}"
        );
        assert!(!backup.exists(), "the backup was created");
        if let Some(before) = before {
            assert_eq!(fixture.stored(), before, "the store changed");
        } else {
            assert!(!fixture.store().exists(), "a missing store was created");
        }
    }
}

/// Offline recovery on a healthy store reports clean without making a backup
/// or changing authority, exactly as the reference does (#297).
#[test]
fn recover_reports_a_healthy_store_without_changes() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let before = fixture.stored();
    let backup = fixture.root.join("backup");
    let receipt = fixture.root.join("backup.receipt.json");
    let args = [
        "recover",
        "--offline",
        "--backup",
        backup.to_str().expect("UTF-8"),
    ];
    let [reference, preview] = BOTH.map(|program| {
        let run = fixture.run(program, &args, &[]);
        assert_eq!(run.exit, Some(0), "{program:?}: {run:?}");
        assert!(run.stderr.is_empty(), "{program:?}: {run:?}");
        assert!(
            run.stdout
                .starts_with("{\"event\":\"recovery\",\"status\":\"clean\","),
            "{program:?}: {run:?}"
        );
        assert_eq!(fixture.stored(), before, "{program:?} changed authority");
        assert!(
            !backup.exists() && !receipt.exists(),
            "{program:?} wrote a backup"
        );
        run
    });
    assert_eq!(preview, reference);
}

/// An offline recovery of a missing repository reports its absence and
/// creates neither a repository nor the requested backup.
#[test]
fn recover_reports_a_missing_store_without_initializing() {
    let fixture = Fixture::new(false);
    let backup = fixture.root.join("backup");
    let args = [
        "recover",
        "--offline",
        "--backup",
        backup.to_str().expect("UTF-8"),
    ];
    let runs = fixture.both(&args, &[]);
    let (reference, _) = &runs[0];
    assert_eq!(reference.exit, Some(1), "{reference:?}");
    assert!(reference.stdout.is_empty(), "{reference:?}");
    assert!(
        reference.stderr.contains("\"event\":\"store-missing\""),
        "{reference:?}"
    );
    same(&runs, "recovery of a missing store");
    assert!(!fixture.store().exists() && !backup.exists());
}

/// Stale lock removal retains the original byte sequence in the backup and
/// leaves the authoritative root and reachable lock records unchanged.
#[test]
fn recover_retains_a_copy_before_removing_stale_state_lock() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let lock_name = "refs/locks/state.lock";
    let store_lock = fixture.store().join(lock_name);
    fs::write(&store_lock, b"interrupted write\n").expect("leave a stale lock");
    let before = fixture.stored();
    fixture.save();
    let [reference, preview] = BOTH.map(|program| {
        fixture.restore();
        let backup = fixture.root.join(format!("backup-{program:?}"));
        let run = fixture.run(
            program,
            &[
                "recover",
                "--offline",
                "--backup",
                backup.to_str().expect("UTF-8"),
            ],
            &[],
        );
        assert_eq!(run.exit, Some(0), "{program:?}: {run:?}");
        assert!(run.stderr.is_empty(), "{program:?}: {run:?}");
        let lines: Vec<_> = run.stdout.lines().collect();
        assert!(
            matches!(lines.as_slice(), [pending, repaired]
                if pending.contains("\"status\":\"pending\"")
                && repaired.contains("\"status\":\"repaired\"")
                && repaired.contains("\"classes\":[\"lock-residue\"]")),
            "{program:?}: {run:?}"
        );
        assert_eq!(
            fs::read(backup.join(lock_name)).expect("backup lock"),
            b"interrupted write\n"
        );
        let receipt = fixture
            .root
            .join(format!("backup-{program:?}.receipt.json"));
        assert_eq!(
            fs::read_to_string(receipt).expect("completed receipt"),
            format!("{}\n", lines.last().expect("the repaired line")),
            "{program:?}: the emitted receipt differs from its disk copy"
        );
        assert!(!store_lock.exists(), "{program:?} left the stale lock");
        assert_eq!(fixture.stored(), before, "{program:?} changed authority");
        run.stdout
            .replace(backup.to_str().expect("UTF-8"), "<backup>")
    });
    assert_eq!(
        preview, reference,
        "receipts must match for the same preserved input"
    );
}
