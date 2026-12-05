//! Authority checks for offline recovery. The probe and planning read bracket
//! enumeration so a change during the planning read cannot authorize a write.

use git_locks_core::{ReadError, STATE_REF, Snapshot, Store};

use crate::claim::Traced;
use crate::decision::{Decision, Reason};
use crate::text::display;

use super::{Class, Finding, refusals, refused};

pub(super) fn planning_read(
    store: &Store,
    reader: &Traced<'_>,
) -> Result<(Vec<u8>, Snapshot), Decision> {
    let probe = reader
        .read_recovery_state()
        .map_err(|error| unreadable(store, &error))?;
    if probe.root.is_none() && !probe.entries.is_empty() {
        return Err(Decision::error(
            Reason::StoreRead,
            "legacy per-ref state: stop all writers, then run git locks migrate --offline",
        ));
    }
    let observed = refs(store)?;
    let snapshot = reader
        .read_recovery_state()
        .map_err(|error| unreadable(store, &error))?;
    if snapshot.root.is_none() && !snapshot.entries.is_empty() {
        return Err(Decision::error(
            Reason::StoreRead,
            "legacy per-ref state: stop all writers, then run git locks migrate --offline",
        ));
    }
    Ok((observed, snapshot))
}

pub(super) fn refs(store: &Store) -> Result<Vec<u8>, Decision> {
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

fn unreadable(store: &Store, read: &ReadError) -> Decision {
    let refs = match refs(store) {
        Ok(refs) => refs,
        Err(failure) => return failure,
    };
    let rows = display(&refs);
    let mut root = None;
    let mut other = 0_usize;
    for (name, oid) in rows.lines().filter_map(|row| row.split_once(' ')) {
        if name == STATE_REF {
            root = Some(oid);
        } else {
            other += 1;
        }
    }
    if let Some(root) = root {
        if other > 0 {
            return refused(
                Class::IncompleteMigration,
                "refs/locks",
                &format!(
                    "the state root and {other} legacy refs coexist: restore the backup taken before migration and migrate again"
                ),
            );
        }
        if matches!(read, ReadError::Corrupt(_)) {
            let missing = missing_objects(store, root);
            if !missing.is_empty() {
                return refusals(missing);
            }
        }
    }
    refused(Class::Other, STATE_REF, &read.to_string())
}

fn missing_objects(store: &Store, root: &str) -> Vec<Finding> {
    let exists = |oid: &str| {
        store
            .git_command(&["cat-file", "-e", oid])
            .status()
            .is_ok_and(|status| status.success())
    };
    if !exists(root) {
        return vec![Finding::new(
            Class::MissingObject,
            STATE_REF,
            format!("the root {root} cannot be read"),
        )];
    }
    let Ok(listing) = store.git_command(&["ls-tree", "-r", root]).output() else {
        return Vec::new();
    };
    if !listing.status.success() {
        return vec![Finding::new(
            Class::MissingObject,
            STATE_REF,
            format!(
                "a subtree of the root cannot be read: {}",
                display(listing.stderr.trim_ascii_end())
            ),
        )];
    }
    let rows = display(&listing.stdout);
    rows.lines()
        .filter_map(|row| {
            let (header, path) = row.split_once('\t')?;
            let (_, oid) = header.rsplit_once(' ')?;
            (!exists(oid)).then(|| {
                Finding::new(
                    Class::MissingObject,
                    path,
                    format!("object {oid} is missing from the store"),
                )
            })
        })
        .collect()
}
