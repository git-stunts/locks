//! Missing path entries can be reconstructed from the validated job records
//! that already grant those paths. The planner never edits a reservation.

use std::collections::{BTreeMap, BTreeSet};

use git_locks_core::{Edit, Record, Snapshot, Store, decode};

use crate::decision::{Decision, Reason};

use super::{Class, refused};

pub(super) fn missing_paths(store: &Store, snapshot: &Snapshot) -> Result<Vec<Edit>, Decision> {
    let read = |detail: &str| Decision::error(Reason::StoreRead, detail);
    let state = decode(snapshot).map_err(|error| read(&error.to_string()))?;
    let carriers: Vec<_> = state
        .entries
        .iter()
        .filter(|entry| entry.name.starts_with(b"jobs/"))
        .filter_map(|entry| match &entry.record {
            Record::Lock(record) => Some(record),
            _ => None,
        })
        .flat_map(|lock| lock.paths().iter().map(move |path| (path.as_str(), lock)))
        .collect();
    let paths: Vec<_> = carriers.iter().map(|(path, _)| *path).collect();
    let hashes = store
        .hash_paths(&paths)
        .map_err(|error| read(&error.to_string()))?;
    let mut expected = BTreeMap::new();
    for (hash, (path, record)) in hashes.into_iter().zip(carriers) {
        let entry = format!("paths/{hash}");
        if let Some(previous) = expected.insert(entry.clone(), record)
            && previous.raw().oid() != record.raw().oid()
        {
            return Err(refused(
                Class::AmbiguousOwnership,
                &entry,
                &format!(
                    "jobs {} and {} both list '{path}'",
                    previous.job(),
                    record.job()
                ),
            ));
        }
    }
    let existing: BTreeSet<_> = snapshot
        .entries
        .iter()
        .map(|entry| entry.name.as_slice())
        .collect();
    Ok(expected
        .into_iter()
        .filter(|(path, _)| !existing.contains(path.as_bytes()))
        .map(|(path, record)| Edit::Put {
            path,
            blob: record.raw().oid().to_owned(),
        })
        .collect())
}
