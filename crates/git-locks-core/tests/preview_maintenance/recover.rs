//! Offline recovery rehearsals against the preview and Bash reference.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;

use super::{BOTH, Fixture, NOW, Program, populated, real_git, same};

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

#[test]
fn recover_revalidates_a_physical_store_that_differs_from_selection() {
    let original = Fixture::new(false);
    populated(&original);
    let replacement = Fixture::new(true);
    populated(&replacement);
    let replacement_store = replacement.store();
    let lock = replacement_store.join("refs/locks/state.lock");
    fs::write(&lock, b"interrupted write\n").expect("leave a stale lock in the replacement");
    let before = (original.stored(), replacement.stored());
    let alias = original.root.join("selected.git");
    symlink(original.store(), &alias).expect("alias the bare store");
    let backup = original.root.join("backup");
    let path = original.shim(
        "git",
        r#"#!/bin/sh
alias_selected=0
validating=0
for arg do
    case "$arg" in
        "--git-dir=$TEST_ALIAS") alias_selected=1 ;;
        --is-bare-repository) validating=1 ;;
    esac
done
if [ "$alias_selected" = 1 ] && [ "$validating" = 1 ]; then
    "$TEST_REAL_GIT" "$@" || exit
    rm "$TEST_ALIAS" && ln -s "$TEST_REPLACEMENT" "$TEST_ALIAS"
else
    exec "$TEST_REAL_GIT" "$@"
fi
"#,
    );
    let real = real_git();
    let run = original.run(
        Program::Preview,
        &[
            "recover",
            "--offline",
            "--backup",
            backup.to_str().expect("UTF-8 backup path"),
        ],
        &[
            ("PATH", &path),
            ("GIT_LOCKS_STORE", alias.as_os_str()),
            ("TEST_ALIAS", alias.as_os_str()),
            ("TEST_REPLACEMENT", replacement_store.as_os_str()),
            ("TEST_REAL_GIT", real.as_os_str()),
        ],
    );
    assert_eq!(
        fs::read_link(alias).expect("selection alias moved"),
        replacement_store
    );
    assert_eq!(
        (run.exit, run.reason().as_str()),
        (Some(2), "store-read"),
        "{run:?}"
    );
    assert!(run.stdout.is_empty(), "{run:?}");
    assert!(
        run.stderr.contains("the lock store must be bare"),
        "{run:?}"
    );
    assert!(!backup.exists(), "recovery created a backup");
    assert!(
        !original.root.join("backup.receipt.json").exists(),
        "recovery created a receipt"
    );
    assert_eq!(
        fs::read(lock).expect("the stale lock remains"),
        b"interrupted write\n"
    );
    assert_eq!((original.stored(), replacement.stored()), before);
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
    let damaged = replace_subtree(&fixture, &original_root, "paths", &damaged_paths);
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

fn replace_subtree(fixture: &Fixture, root: &str, subtree: &str, rows: &str) -> String {
    let replacement = fixture.git_input(&["mktree"], rows);
    let entries = fixture.git(&["ls-tree", root]);
    let mut new_root = String::new();
    for line in entries.lines() {
        let (_, name) = line.split_once('\t').expect("root entry");
        if name == subtree {
            writeln!(new_root, "040000 tree {replacement}\t{subtree}").expect("write tree entry");
        } else {
            new_root.push_str(line);
            new_root.push('\n');
        }
    }
    fixture.git_input(&["mktree"], &new_root)
}

/// Install the pre-acquisition record from the #142 expiry rehearsal in both
/// locations that would otherwise appear to grant the legacy path.
fn add_legacy_record(fixture: &Fixture, original_root: &str, expires: u64) {
    let record = format!(
        "schema: git-locks/1\njob: legacy\nholder: carol\nclaimed: 10\nexpires: {expires}\nfamily: 0\npaths:\nlegacy/a.md\n"
    );
    let oid = fixture.git_input(&["hash-object", "-w", "--stdin"], &record);
    let jobs = fixture.git(&["ls-tree", &format!("{original_root}:jobs")]);
    let paths = fixture.git(&["ls-tree", &format!("{original_root}:paths")]);
    let path_hash = fixture.git_input(&["hash-object", "--stdin"], "legacy/a.md");
    let with_job = replace_subtree(
        fixture,
        original_root,
        "jobs",
        &format!("{jobs}\n100644 blob {oid}\tlegacy\n"),
    );
    let damaged = replace_subtree(
        fixture,
        &with_job,
        "paths",
        &format!("{paths}\n100644 blob {oid}\t{path_hash}\n"),
    );
    assert_ne!(
        damaged, original_root,
        "the witness did not add the legacy record"
    );
    fixture.git(&["update-ref", "refs/locks/state", &damaged, original_root]);
}

#[test]
fn recover_removes_only_expired_legacy_record_and_its_index() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let original_root = fixture.git(&["rev-parse", "refs/locks/state"]);
    add_legacy_record(&fixture, &original_root, 70);
    fixture.save();
    for program in BOTH {
        fixture.restore();
        let backup = fixture.root.join(format!("legacy-backup-{program:?}"));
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
            run.stdout.contains("\"classes\":[\"malformed-record\"]"),
            "{program:?}: {run:?}"
        );
        assert_eq!(
            fixture.git(&["rev-parse", "refs/locks/state"]),
            original_root
        );
    }
}

#[test]
fn recover_refuses_a_legacy_record_that_may_still_be_live() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let original_root = fixture.git(&["rev-parse", "refs/locks/state"]);
    add_legacy_record(&fixture, &original_root, NOW + 50);
    let authority = fixture.stored();
    let backup = fixture.root.join("legacy-backup");
    let args = [
        "recover",
        "--offline",
        "--backup",
        backup.to_str().expect("UTF-8"),
    ];
    for program in BOTH {
        let run = fixture.run(program, &args, &[]);
        assert_eq!(run.exit, Some(1), "{program:?}: {run:?}");
        assert!(run.stdout.is_empty(), "{program:?}: {run:?}");
        assert!(
            run.stderr.contains("\"class\":\"malformed-record\""),
            "{program:?}: {run:?}"
        );
        assert_eq!(fixture.stored(), authority, "{program:?} changed authority");
        assert!(!backup.exists(), "{program:?} created a backup");
    }
}

/// A refusal includes every incompatible class in the observed store, while
/// leaving even the underlying stale lock and damaged authority untouched.
#[test]
fn recover_reports_both_record_and_lock_refusals_in_self_mode() {
    let fixture = Fixture::new(true);
    populated(&fixture);
    let original_root = fixture.git(&["rev-parse", "refs/locks/state"]);
    add_legacy_record(&fixture, &original_root, NOW + 50);
    let lock = fixture.store().join("packed-refs.lock");
    fs::write(&lock, b"subject repository is in use\n").expect("leave a self-mode lock");
    let authority = fixture.stored();
    let backup = fixture.root.join("backup");
    let args = [
        "recover",
        "--offline",
        "--backup",
        backup.to_str().expect("UTF-8"),
    ];
    for program in BOTH {
        let run = fixture.run(program, &args, &[]);
        assert_eq!(run.exit, Some(1), "{program:?}: {run:?}");
        assert!(run.stdout.is_empty(), "{program:?}: {run:?}");
        for class in ["malformed-record", "lock-residue"] {
            assert!(
                run.stderr.contains(&format!("\"class\":\"{class}\"")),
                "{program:?}: {run:?}"
            );
        }
        assert_eq!(fixture.stored(), authority);
        assert_eq!(
            fs::read(&lock).expect("Git lock file"),
            b"subject repository is in use\n"
        );
        assert!(!backup.exists());
    }
}
