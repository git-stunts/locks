//! The read-only entrance to offline recovery: select without initializing,
//! validate the backup destination, and distinguish a clean store from work
//! that would require a verified backup and a guarded write.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use git_locks_core::{Selection, Store, diagnose, select_existing_store};

use crate::decision::{Decision, Reason};
use crate::environment::Environment;
use crate::maintenance::{first_lock, missing};
use crate::text::{display, json_string};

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
    backup_destination(backup, &physical)?;

    // A partial port must never call a damaged store clean. Until the repair
    // path is available, retain the preview's refusal for those stores.
    let unavailable = || Decision::not_available("recover");
    if environment
        .get("GIT_LOCKS_DOCTOR_APPEND")
        .is_some_and(|path| !path.is_empty())
    {
        return Err(unavailable());
    }
    let store =
        Store::with_environment(&physical, environment.variables().iter().cloned()).selected();
    let snapshot = store.read_state().map_err(|_| unavailable())?;
    let findings =
        diagnose(&snapshot, now, |paths| store.hash_paths(paths)).map_err(|_| unavailable())?;
    if findings
        .iter()
        .any(|finding| finding.check != "parent-expired")
        || !matches!(first_lock(&physical, &physical), Ok(None))
    {
        return Err(unavailable());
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

fn backup_destination(request: &OsStr, store: &Path) -> Result<(), Decision> {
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
    Ok(())
}
