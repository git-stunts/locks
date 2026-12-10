//! A read-only plan for offline recovery. It classifies one immutable root
//! and never creates a reservation, extends one, or chooses an owner.

mod records;

use std::collections::{BTreeMap, BTreeSet};

use crate::decode::{Role, role};
use crate::{Edit, ReadError, Snapshot, diagnose, is_live};

use self::records::{Inventory, expiry};

/// The diagnosis behind a refusal, from the offline recovery decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryProblem {
    /// A path or lease may have more than one owner.
    AmbiguousOwnership,
    /// A record cannot be decoded and is not safe to remove.
    MalformedRecord,
    /// A finding outside the accepted repair classes.
    Other,
}

/// A named structural refusal. A non-empty set of refusals prohibits every
/// repair in the observed store.
#[derive(Debug, PartialEq, Eq)]
pub struct RecoveryFinding {
    /// The reported refusal class.
    pub problem: RecoveryProblem,
    /// The entry or relation being refused.
    pub subject: String,
    /// Why this cannot be safely repaired.
    pub detail: String,
}

impl RecoveryFinding {
    fn new(
        problem: RecoveryProblem,
        subject: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            problem,
            subject: subject.into(),
            detail: detail.into(),
        }
    }
}

/// Changes derived from the observed snapshot. The caller must obtain a
/// verified backup before resolving the generation tokens or applying edits.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RecoveryPlan {
    /// All entry changes with known replacement object IDs.
    pub edits: Vec<Edit>,
    /// Semaphores whose expired malformed slot removal must renew generation.
    pub renew_generations: BTreeSet<String>,
    /// A malformed expired reservation was removed.
    pub malformed_removed: bool,
    /// A path index entry was added, redirected or removed as an index repair.
    pub path_index_repaired: bool,
}

/// A repair plan, or every finding that rules repair out.
#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryDecision {
    /// The root has only permitted repairs. An empty plan means no root edit.
    Plan(RecoveryPlan),
    /// The store cannot be safely repaired.
    Refused(Vec<RecoveryFinding>),
}

fn nul_refusal(snapshot: &Snapshot) -> Option<RecoveryFinding> {
    let contaminated: BTreeSet<&str> = snapshot
        .blobs
        .iter()
        .filter_map(|(oid, bytes)| bytes.contains(&0).then_some(oid.as_str()))
        .collect();
    let first = contaminated.first()?;
    if let Some(entry) = snapshot.entries.iter().find(|entry| {
        contaminated.contains(entry.oid.as_str())
            && !matches!(role(&entry.name), Ok(Role::Lock { .. } | Role::Slot { .. }))
    }) {
        return Some(RecoveryFinding::new(
            RecoveryProblem::Other,
            crate::STATE_REF,
            format!("non-reservation blob {} contains a NUL byte", entry.oid),
        ));
    }
    Some(RecoveryFinding::new(
        RecoveryProblem::MalformedRecord,
        crate::STATE_REF,
        format!(
            "a record holds a NUL byte, so its expiry cannot be read: record {first} contains a NUL byte"
        ),
    ))
}

/// Analyze the observed root using the ordinary diagnostic predicate set and
/// the explicit offline approval rules for malformed records and the index.
/// `hash_paths` names canonical `paths/` entries without writing objects.
///
/// # Errors
/// Returns the error from diagnosis, an unreadable record or a hash failure.
pub fn plan_recovery(
    snapshot: &Snapshot,
    now: u64,
    hash_paths: impl Fn(&[&str]) -> Result<Vec<String>, ReadError>,
) -> Result<RecoveryDecision, ReadError> {
    if let Some(refusal) = nul_refusal(snapshot) {
        return Ok(RecoveryDecision::Refused(vec![refusal]));
    }
    let findings = diagnose(snapshot, now, &hash_paths)?;
    let doctor_clear = findings
        .iter()
        .all(|finding| finding.check == "parent-expired");
    let mut refusals: Vec<_> = findings
        .into_iter()
        .filter_map(|finding| {
            let problem = match finding.check {
                "record-decodes" | "sem-record" | "path-ref-missing" | "path-ref-elsewhere"
                | "path-ref-orphan" | "path-ref-stray" | "parent-expired" => return None,
                "path-overlap" => RecoveryProblem::AmbiguousOwnership,
                _ => RecoveryProblem::Other,
            };
            Some(RecoveryFinding::new(
                problem,
                finding.subject,
                format!("{}: {}", finding.check, finding.detail),
            ))
        })
        .collect();
    let inventory = Inventory::read(snapshot, now, &mut refusals)?;
    let expected = expected_paths(&inventory, &hash_paths, &mut refusals)?;
    let mut plan = inventory.repair_edits();
    repair_paths(
        snapshot,
        &inventory,
        &expected,
        now,
        &mut plan,
        &mut refusals,
    )?;
    if !doctor_clear && plan.edits.is_empty() && refusals.is_empty() {
        refusals.push(RecoveryFinding::new(
            RecoveryProblem::Other,
            crate::STATE_REF,
            "doctor reports findings that no repair addresses, so the store is not clean; run git locks doctor",
        ));
    }
    if refusals.is_empty() {
        Ok(RecoveryDecision::Plan(plan))
    } else {
        Ok(RecoveryDecision::Refused(refusals))
    }
}

type Paths<'a> = BTreeMap<String, &'a crate::LockRecord>;

fn expected_paths<'a>(
    inventory: &'a Inventory,
    hash_paths: &impl Fn(&[&str]) -> Result<Vec<String>, ReadError>,
    refusals: &mut Vec<RecoveryFinding>,
) -> Result<Paths<'a>, ReadError> {
    let carriers: Vec<_> = inventory
        .jobs
        .iter()
        .flat_map(|lock| lock.paths().iter().map(move |path| (path.as_str(), lock)))
        .collect();
    let paths: Vec<_> = carriers.iter().map(|(path, _)| *path).collect();
    let mut expected = BTreeMap::new();
    for (hash, (path, owner)) in hash_paths(&paths)?.into_iter().zip(carriers) {
        let entry = format!("paths/{hash}");
        if let Some(previous) = expected.insert(entry.clone(), owner)
            && owner.raw().oid() != previous.raw().oid()
        {
            refusals.push(RecoveryFinding::new(
                RecoveryProblem::AmbiguousOwnership,
                entry,
                format!(
                    "jobs {} and {} both list '{path}'",
                    previous.job(),
                    owner.job()
                ),
            ));
        }
    }
    Ok(expected)
}

fn repair_paths(
    snapshot: &Snapshot,
    inventory: &Inventory,
    expected: &Paths<'_>,
    now: u64,
    plan: &mut RecoveryPlan,
    refusals: &mut Vec<RecoveryFinding>,
) -> Result<(), ReadError> {
    let mut found = BTreeSet::new();
    for entry in snapshot
        .entries
        .iter()
        .filter(|entry| entry.name.starts_with(b"paths/"))
    {
        let name = String::from_utf8_lossy(&entry.name).into_owned();
        let oid = entry.oid.as_str();
        let redirected = expected.get(&name).map(|owner| owner.raw().oid());
        found.insert(name.clone());
        if redirected == Some(oid) && !inventory.expired_legacy_jobs.contains(oid) {
            continue;
        }
        if inventory.expired_legacy_jobs.contains(oid) {
            if let Some(blob) = redirected {
                plan.edits.push(Edit::Put {
                    path: name,
                    blob: blob.to_owned(),
                });
                plan.path_index_repaired = true;
            } else {
                plan.edits.push(Edit::Delete { path: name });
            }
        } else if inventory.named_jobs.contains(oid)
            || expiry(records::blob(snapshot, entry)?).is_some_and(|expires| !is_live(expires, now))
        {
            plan.edits.push(match redirected {
                Some(blob) => Edit::Put {
                    path: name,
                    blob: blob.to_owned(),
                },
                None => Edit::Delete { path: name },
            });
            plan.path_index_repaired = true;
        } else {
            refusals.push(RecoveryFinding::new(
                RecoveryProblem::AmbiguousOwnership,
                name,
                format!("points at record {oid}, which no job entry names and which may still be live: the release or the job entry was lost, and the store cannot say which"),
            ));
        }
    }
    for (path, owner) in expected.iter().filter(|(path, _)| !found.contains(*path)) {
        plan.edits.push(Edit::Put {
            path: path.clone(),
            blob: owner.raw().oid().to_owned(),
        });
        plan.path_index_repaired = true;
    }
    Ok(())
}
