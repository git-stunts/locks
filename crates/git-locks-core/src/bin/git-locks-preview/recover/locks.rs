//! The offline lock census. Recovery can remove only regular files in Git's
//! lock-store namespace, plus packed-refs.lock in a dedicated store.

use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use git_locks_core::Store;

use crate::decision::{Decision, Reason};
use crate::text::display;

use super::{Class, Finding};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct StoreLock {
    pub(super) relative: PathBuf,
    device: u64,
    inode: u64,
    modified: i64,
    modified_ns: i64,
    bytes: u64,
    content: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Census {
    pub(super) removable: Vec<StoreLock>,
    pub(super) refusals: Vec<Finding>,
}

pub(super) fn scan(store: &Store, physical: &Path, is_self: bool) -> Result<Census, Decision> {
    let read = || Decision::error(Reason::StoreRead, "cannot search the store for lock files");
    let mut pending = vec![PathBuf::new()];
    let mut observed = Census::default();
    while let Some(directory) = pending.pop() {
        for file in fs::read_dir(physical.join(&directory)).map_err(|_| read())? {
            let file = file.map_err(|_| read())?;
            let relative = directory.join(file.file_name());
            let metadata = fs::symlink_metadata(file.path()).map_err(|_| read())?;
            if file.file_name().as_bytes().ends_with(b".lock") {
                match check(store, relative, &file.path(), &metadata, is_self) {
                    Ok(lock) => observed.removable.push(lock),
                    Err(refusal) => observed.refusals.push(refusal),
                }
                continue;
            }
            if metadata.is_dir() {
                pending.push(relative);
            }
        }
    }
    observed
        .removable
        .sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(observed)
}

fn check(
    store: &Store,
    relative: PathBuf,
    absolute: &Path,
    metadata: &fs::Metadata,
    is_self: bool,
) -> Result<StoreLock, Finding> {
    let refuse = |detail: &str| {
        Finding::new(
            Class::LockResidue,
            display(relative.as_os_str().as_bytes()),
            detail,
        )
    };
    if !metadata.is_file() {
        return Err(refuse("not a regular lock file"));
    }
    if relative == Path::new("packed-refs.lock") && is_self {
        return Err(refuse(
            "in a self-mode store it may belong to the project's own Git, which the offline assertion does not cover",
        ));
    }
    if !relative.starts_with("refs/locks") && relative != Path::new("packed-refs.lock") {
        return Err(refuse(
            "only lock files under refs/locks/, and packed-refs.lock in a dedicated store, are removed",
        ));
    }
    let output = store
        .git_command(&["hash-object", "--no-filters", "--"])
        .arg(absolute)
        .output()
        .map_err(|error| refuse(&format!("cannot compare the lock file: {error}")))?;
    if !output.status.success() {
        return Err(refuse("cannot compare the lock file"));
    }
    Ok(StoreLock {
        relative,
        device: metadata.dev(),
        inode: metadata.ino(),
        modified: metadata.mtime(),
        modified_ns: metadata.mtime_nsec(),
        bytes: metadata.size(),
        content: output.stdout,
    })
}
