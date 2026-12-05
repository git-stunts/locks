//! The record authority in a recovery snapshot. The ordinary decoders handle
//! current records. A separate conservative read of legacy expiry and parent
//! headers can prove an undecodable record safe to remove, never live to use.

use std::collections::BTreeSet;

use crate::decode::{Role, lock_record, meta_record, role, slot_record};
use crate::{Edit, Entry, LockRecord, ReadError, Snapshot};

use super::{RecoveryFinding, RecoveryPlan, RecoveryProblem};

#[derive(Default)]
pub(super) struct Inventory {
    pub(super) jobs: Vec<LockRecord>,
    pub(super) named_jobs: BTreeSet<String>,
    pub(super) expired_legacy_jobs: BTreeSet<String>,
    expired_entries: BTreeSet<String>,
    renew_generations: BTreeSet<String>,
}

impl Inventory {
    pub(super) fn read(
        snapshot: &Snapshot,
        now: u64,
        findings: &mut Vec<RecoveryFinding>,
    ) -> Result<Self, ReadError> {
        let mut inventory = Self::default();
        let parents = parents_named(snapshot)?;
        for entry in &snapshot.entries {
            let bytes = blob(snapshot, entry)?;
            let name = String::from_utf8_lossy(&entry.name);
            match role(&entry.name) {
                Ok(Role::Lock { job: Some(job) }) => {
                    inventory.job(entry, job, bytes, now, &parents, findings);
                }
                Ok(Role::Slot { semaphore, job }) => {
                    inventory.slot(entry, semaphore, job, bytes, now, findings);
                }
                Ok(Role::Meta { semaphore }) => {
                    match meta_record(entry.oid.clone(), bytes.to_vec()) {
                        Ok(meta) if meta.semaphore().as_bytes() == semaphore => {}
                        Ok(_) => findings.push(RecoveryFinding::new(
                            RecoveryProblem::Other,
                            name.into_owned(),
                            format!("meta record {} names another semaphore", entry.oid),
                        )),
                        Err(error) => findings.push(RecoveryFinding::new(
                            RecoveryProblem::Other,
                            name.into_owned(),
                            format!(
                                "meta record {}: {error}; a capacity cannot be derived",
                                entry.oid
                            ),
                        )),
                    }
                }
                _ => {}
            }
        }
        Ok(inventory)
    }

    pub(super) fn repair_edits(&self) -> RecoveryPlan {
        RecoveryPlan {
            edits: self
                .expired_entries
                .iter()
                .map(|path| Edit::Delete { path: path.clone() })
                .collect(),
            renew_generations: self.renew_generations.clone(),
            malformed_removed: !self.expired_entries.is_empty(),
            path_index_repaired: false,
        }
    }

    fn job(
        &mut self,
        entry: &Entry,
        job: &[u8],
        bytes: &[u8],
        now: u64,
        parents: &BTreeSet<&[u8]>,
        findings: &mut Vec<RecoveryFinding>,
    ) {
        self.named_jobs.insert(entry.oid.clone());
        let problem = match lock_record(entry.oid.clone(), bytes.to_vec()) {
            Ok(record) => {
                if record.job().as_bytes() == job {
                    self.jobs.push(record);
                }
                return;
            }
            Err(error) => error,
        };
        let ambiguity = if header_values(bytes, b"parent:").take(2).count() > 1 {
            Some("it has more than one parent header, so its family is ambiguous".to_owned())
        } else if let Some(expires) = expiry(bytes) {
            if expires > now {
                Some(format!(
                    "it expires at {expires}, after {now}, so it may still be live"
                ))
            } else if parents.contains(job) {
                Some(
                    "another job names it as parent, and removing it would change a family"
                        .to_owned(),
                )
            } else {
                None
            }
        } else {
            Some("its expiry cannot be read, so it may still be live".to_owned())
        };
        let name = String::from_utf8_lossy(&entry.name).into_owned();
        if let Some(ambiguity) = ambiguity {
            findings.push(RecoveryFinding::new(
                RecoveryProblem::MalformedRecord,
                name,
                format!("record {}: {problem}; {ambiguity}", entry.oid),
            ));
        } else {
            self.expired_legacy_jobs.insert(entry.oid.clone());
            self.expired_entries.insert(name);
        }
    }

    fn slot(
        &mut self,
        entry: &Entry,
        semaphore: &[u8],
        job: &[u8],
        bytes: &[u8],
        now: u64,
        findings: &mut Vec<RecoveryFinding>,
    ) {
        let name = String::from_utf8_lossy(&entry.name).into_owned();
        match slot_record(entry.oid.clone(), bytes.to_vec()) {
            Ok(slot)
                if slot.semaphore().as_bytes() == semaphore && slot.job().as_bytes() == job => {}
            Ok(_) => findings.push(RecoveryFinding::new(
                RecoveryProblem::Other,
                name,
                format!("slot record {} names another semaphore or job", entry.oid),
            )),
            Err(_) if expiry(bytes).is_some_and(|expires| expires <= now) => {
                self.expired_entries.insert(name);
                self.renew_generations
                    .insert(String::from_utf8_lossy(semaphore).into_owned());
            }
            Err(error) => findings.push(RecoveryFinding::new(
                RecoveryProblem::MalformedRecord,
                name,
                format!("slot record {}: {error}; it may still be live", entry.oid),
            )),
        }
    }
}

pub(super) fn blob<'a>(snapshot: &'a Snapshot, entry: &Entry) -> Result<&'a [u8], ReadError> {
    snapshot
        .blobs
        .get(&entry.oid)
        .map(Vec::as_slice)
        .ok_or_else(|| ReadError::Corrupt(format!("missing recovery record {}", entry.oid)))
}

fn header_values<'a>(bytes: &'a [u8], name: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    bytes
        .split(|byte| *byte == b'\n')
        .take_while(|line| *line != b"paths:")
        .filter_map(|line| line.strip_prefix(name))
}

fn parents_named(snapshot: &Snapshot) -> Result<BTreeSet<&[u8]>, ReadError> {
    let mut parents = BTreeSet::new();
    for entry in snapshot
        .entries
        .iter()
        .filter(|entry| entry.name.starts_with(b"jobs/"))
    {
        for value in header_values(blob(snapshot, entry)?, b"parent:") {
            let parent = value.strip_prefix(b" ").unwrap_or(value);
            if !parent.is_empty() {
                parents.insert(parent);
            }
        }
    }
    Ok(parents)
}

pub(super) fn expiry(bytes: &[u8]) -> Option<u64> {
    if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return None;
    }
    let mut headers = header_values(bytes, b"expires:");
    let value = headers.next()?.strip_prefix(b" ")?;
    if headers.next().is_some() || value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let expires: u64 = std::str::from_utf8(value).ok()?.parse().ok()?;
    (expires <= i64::MAX.unsigned_abs()).then_some(expires)
}
