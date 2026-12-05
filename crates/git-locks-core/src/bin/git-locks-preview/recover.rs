//! Offline recovery inspects one authority, requires a verified backup
//! before a repair, then removes permitted stale lock files and publishes
//! planned repairs against that authority.

mod backup;
mod index;
mod locks;
mod receipt;

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use git_locks_core::{
    Backend, Edit, GitCli, Publication, RetryPolicy, STATE_REF, Selection, Snapshot, Store,
    diagnose, select_existing_store,
};

use crate::claim::test_gate;
use crate::decision::{Decision, Reason, Stream};
use crate::doctor;
use crate::environment::Environment;
use crate::maintenance::{missing, subject};
use crate::text::{display, json_string};

use backup::BackupPaths;
use locks::StoreLock;
use receipt::{Receipt, Status};

pub(crate) fn run(environment: &Environment, backup: &OsStr, now: u64) -> Decision {
    inspect(environment, backup, now).unwrap_or_else(|refusal| refusal)
}

fn inspect(environment: &Environment, backup: &OsStr, now: u64) -> Result<Decision, Decision> {
    let cwd = std::env::current_dir()
        .map_err(|_| Decision::error(Reason::StoreRead, "cannot resolve the working directory"))?;
    let selected = match select_existing_store(environment.variables(), &cwd)
        .map_err(|error| crate::selection_refusal(&error))?
    {
        Selection::Store(selected) => selected,
        Selection::Missing(path) => return Err(missing(&path)),
    };
    let physical = fs::canonicalize(&selected.path).map_err(|_| {
        Decision::error(
            Reason::StoreRead,
            &format!(
                "cannot resolve the store directory: {}",
                selected.path.display()
            ),
        )
    })?;
    if physical.as_os_str().as_bytes().contains(&b'\n') {
        return Err(Decision::error(
            Reason::StoreRead,
            "the physical store path must not contain a newline",
        ));
    }
    let paths = backup_destination(backup, &physical)?;
    let is_self = selected.is_self || subject(environment).is_some_and(|common| common == physical);

    // Keep refusing damage classes whose recovery logic is still unported.
    let unavailable = || Decision::not_available("recover");
    if environment
        .get("GIT_LOCKS_DOCTOR_APPEND")
        .is_some_and(|path| !path.is_empty())
    {
        return Err(unavailable());
    }
    let store =
        Store::with_environment(&physical, environment.variables().iter().cloned()).selected();
    let refs = authority(&store)?;
    let snapshot = store.read_state().map_err(|_| unavailable())?;
    let findings =
        diagnose(&snapshot, now, |paths| store.hash_paths(paths)).map_err(|_| unavailable())?;
    if findings
        .iter()
        .any(|finding| !matches!(finding.check, "parent-expired" | "path-ref-missing"))
    {
        return Err(unavailable());
    }
    let edits = if findings
        .iter()
        .any(|finding| finding.check == "path-ref-missing")
    {
        let edits = index::missing_paths(&store, &snapshot)?;
        if edits.is_empty() {
            return Err(unavailable());
        }
        edits
    } else {
        Vec::new()
    };
    let locks = locks::scan(&store, &physical, is_self)?;
    if !locks.is_empty() || !edits.is_empty() {
        return Recovery {
            environment,
            store,
            physical,
            paths,
            is_self,
        }
        .repair(&Basis {
            refs,
            snapshot,
            locks,
            edits,
        });
    }
    let root = snapshot
        .root
        .as_deref()
        .map_or_else(|| "null".to_owned(), json_string);
    let directory = json_string(&display(physical.as_os_str().as_bytes()));
    Ok(Decision::output(format!(
        "{{\"event\":\"recovery\",\"status\":\"clean\",\"store\":{directory},\"root\":{root}}}"
    )))
}

fn backup_destination(request: &OsStr, store: &Path) -> Result<BackupPaths, Decision> {
    let given = request.as_bytes();
    let usage = |detail: &str| Decision::error(Reason::Usage, detail);
    let newline = || usage("recover: the backup path must not contain a newline");
    if given.contains(&b'\n') {
        return Err(newline());
    }
    let end = given
        .iter()
        .rposition(|byte| *byte != b'/')
        .map_or(0, |i| i + 1);
    let trimmed = &given[..end];
    let split = trimmed.iter().rposition(|byte| *byte == b'/');
    let (parent, name) = match split {
        None => (&b"."[..], trimmed),
        Some(0) => (&b"/"[..], &trimmed[1..]),
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
    };
    if matches!(name, b"" | b"." | b"..") {
        return Err(usage(&format!(
            "recover: the backup path must name a new directory: {}",
            display(given)
        )));
    }
    let parent_path = fs::canonicalize(Path::new(OsStr::from_bytes(parent)))
        .ok()
        .filter(|path| path.is_dir())
        .ok_or_else(|| {
            usage(&format!(
                "recover: the backup's parent directory does not exist: {}",
                display(parent)
            ))
        })?;
    if parent_path.as_os_str().as_bytes().contains(&b'\n') {
        return Err(newline());
    }
    let backup = parent_path.join(OsStr::from_bytes(name));
    let mut receipt = backup.as_os_str().to_os_string();
    receipt.push(".receipt.json");
    for (kind, path) in [
        ("backup", backup.as_path()),
        ("receipt", Path::new(&receipt)),
    ] {
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(usage(&format!(
                    "recover: the {kind} path already exists: {}",
                    path.display()
                )));
            }
            Err(error) => {
                return Err(usage(&format!(
                    "recover: cannot inspect the {kind} path: {}: {error}",
                    path.display()
                )));
            }
        }
    }
    if backup.starts_with(store) {
        return Err(usage("recover: the backup must be outside the store"));
    }
    Ok(BackupPaths {
        directory: backup,
        receipt: PathBuf::from(receipt),
    })
}

struct Recovery<'a> {
    environment: &'a Environment,
    store: Store,
    physical: PathBuf,
    paths: BackupPaths,
    is_self: bool,
}

struct Basis {
    refs: Vec<u8>,
    snapshot: Snapshot,
    locks: Vec<StoreLock>,
    edits: Vec<Edit>,
}

impl Recovery<'_> {
    fn repair(&self, basis: &Basis) -> Result<Decision, Decision> {
        let proof = self
            .paths
            .make(self.environment, &self.store, &self.physical)
            .map_err(|error| refused(Class::Backup, &error.subject, &error.detail))?;
        let root = basis.snapshot.root.as_deref();
        let mut classes = Vec::new();
        if !basis.locks.is_empty() {
            classes.push(Class::LockResidue);
        }
        if !basis.edits.is_empty() {
            classes.push(Class::PathIndex);
        }
        let receipt = Receipt {
            physical: &self.physical,
            backup: &self.paths,
            before: root,
            proof: &proof,
            classes: &classes,
        };
        receipt.write(Status::Pending)?;
        let changed = !authority(&self.store).is_ok_and(|refs| refs == basis.refs)
            || !locks::scan(&self.store, &self.physical, self.is_self)
                .is_ok_and(|locks| locks == basis.locks);
        if changed {
            receipt.write(Status::Refused)?;
            return Err(refused(
                Class::ConcurrentWriter,
                STATE_REF,
                "the root or a lock file changed after the backup: a client is still running",
            ));
        }
        for lock in &basis.locks {
            if fs::remove_file(self.physical.join(&lock.relative)).is_err() {
                receipt.write(Status::Failed)?;
                return Err(Decision::error(
                    Reason::StoreWrite,
                    "cannot remove a stale lock file",
                ));
            }
        }
        let repaired = self.publish(basis, &receipt)?;
        let root = repaired.as_deref().or(root);
        if !doctor::healthy(self.environment, &self.physical) {
            receipt.write(Status::FailedAfter { root })?;
            return Err(Decision::error(
                Reason::StoreWrite,
                "the repaired store does not pass git locks doctor; restore the backup",
            ));
        }
        receipt.write(Status::Repaired { root })?;
        Ok(Decision {
            lines: Vec::new(),
            exit: 0,
        })
    }

    fn publish(&self, basis: &Basis, receipt: &Receipt<'_>) -> Result<Option<String>, Decision> {
        if basis.edits.is_empty() {
            return Ok(None);
        }
        let backend = GitCli::new(&self.store).with_lock_retry(RetryPolicy {
            attempts: 1,
            ..RetryPolicy::LOCK_BUSY
        });
        test_gate(self.environment, "GIT_LOCKS_PAUSE_BEFORE_COMMIT");
        match backend.publish(basis.snapshot.root.as_deref(), &basis.edits, None) {
            Publication::Published(root) => Ok(Some(root)),
            Publication::RootMismatch(detail) => {
                receipt.write(Status::Refused)?;
                Err(refused(
                    Class::ConcurrentWriter,
                    STATE_REF,
                    &format!("the root moved during the repair; nothing was published: {detail}"),
                ))
            }
            Publication::LockBusy(detail)
            | Publication::Failed(detail)
            | Publication::Uncertain(detail) => {
                receipt.write(Status::Failed)?;
                Err(Decision::error(
                    Reason::StoreWrite,
                    &format!("could not publish the repaired root: {detail}"),
                ))
            }
        }
    }
}

fn authority(store: &Store) -> Result<Vec<u8>, Decision> {
    let output = store
        .git_command(&[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/locks/",
        ])
        .output()
        .map_err(|error| {
            Decision::error(Reason::StoreRead, &format!("for-each-ref failed: {error}"))
        })?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(Decision::error(
            Reason::StoreRead,
            &format!(
                "for-each-ref failed: {}",
                display(output.stderr.trim_ascii_end())
            ),
        ));
    }
    Ok(output.stdout)
}

#[derive(Clone, Copy)]
enum Class {
    AmbiguousOwnership,
    Backup,
    ConcurrentWriter,
    LockResidue,
    PathIndex,
}

impl Class {
    const fn name(self) -> &'static str {
        match self {
            Self::AmbiguousOwnership => "ambiguous-ownership",
            Self::Backup => "backup",
            Self::ConcurrentWriter => "concurrent-writer",
            Self::LockResidue => "lock-residue",
            Self::PathIndex => "path-index",
        }
    }
}

fn refused(class: Class, subject: &str, detail: &str) -> Decision {
    let class = class.name();
    let line = format!(
        "{{\"event\":\"refused\",\"reason\":\"recovery\",\"class\":\"{class}\",\"subject\":{},\"detail\":{}}}",
        json_string(subject),
        json_string(detail),
    );
    Decision {
        lines: vec![(Stream::Stderr, line)],
        exit: 1,
    }
}
