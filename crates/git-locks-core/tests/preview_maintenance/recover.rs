//! Offline recovery rehearsals against the preview and Bash reference.

use std::fmt::Write as _;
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

/// The missing path index is rebuilt from the original job record, with no
/// reservation edits. Both implementations start from the same damaged root.
#[test]
fn recover_rebuilds_a_missing_path_entry_from_its_job() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let healthy = fixture.entries();
    let original_root = fixture.git(&["rev-parse", "refs/locks/state"]);
    let path_hash = fixture.git_input(&["hash-object", "--stdin"], "src/a.md");
    let paths = fixture.git(&["ls-tree", "refs/locks/state:paths"]);
    let mut damaged_paths = String::new();
    for line in paths.lines() {
        let (_, name) = line.split_once('\t').expect("path index entry");
        if name != path_hash {
            damaged_paths.push_str(line);
            damaged_paths.push('\n');
        }
    }
    let new_paths = fixture.git_input(&["mktree"], &damaged_paths);
    let entries = fixture.git(&["ls-tree", "refs/locks/state"]);
    let mut damaged_tree = String::new();
    for line in entries.lines() {
        let (_, name) = line.split_once('\t').expect("root entry");
        if name == "paths" {
            writeln!(damaged_tree, "040000 tree {new_paths}\tpaths").expect("write tree entry");
        } else {
            damaged_tree.push_str(line);
            damaged_tree.push('\n');
        }
    }
    let damaged = fixture.git_input(&["mktree"], &damaged_tree);
    assert_ne!(
        damaged, original_root,
        "the witness did not damage the root"
    );
    fixture.git(&["update-ref", "refs/locks/state", &damaged, &original_root]);
    fixture.save();
    for program in BOTH {
        fixture.restore();
        let backup = fixture.root.join(format!("index-backup-{program:?}"));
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
        assert!(
            run.stdout.contains("\"classes\":[\"path-index\"]"),
            "{program:?}: {run:?}"
        );
        assert_eq!(
            fixture.entries(),
            healthy,
            "{program:?} changed a reservation"
        );
        assert_eq!(
            fixture.git(&["rev-parse", "refs/locks/state"]),
            original_root
        );
    }
}
