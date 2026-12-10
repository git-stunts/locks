//! The reservation invariants, each defined once, and the relationship check
//! that evaluates them over a decoded [`State`] in two modes.
//!
//! Liveness ([`is_live`]), lease arithmetic ([`lease_expiry`],
//! [`lease_room`]), path coverage ([`ancestors`], [`covers`]), family
//! admissibility ([`holders_agree`], [`on_parent_cycle`], [`has_children`],
//! [`family_admissible`]) and semaphore room ([`live_slot_count`],
//! [`within_capacity`], [`has_room`]) live here and nowhere else in the crate.
//! A crate test fails if a statement in another module compares a value it
//! names `expires`; it cannot see a comparison through a renamed variable, so
//! new liveness checks are also reviewed against this module.
//!
//! [`validate_relations`] is the mutation mode: it stops at the first
//! violation and returns it as a [`ReadError::Relation`], which maps to
//! `store-read`. It refuses every root that `validate_relations` in
//! `lib/057-state-invariants.sh` refuses, with the same detail. [`diagnose_relations`]
//! is the diagnosis mode: it returns every violation, each with the code the
//! Bash `doctor` (`lib/175-doctor.sh`) reports for it. Both run one evaluation
//! and differ only in what they do with a violation, so they cannot disagree
//! about a root: the mutation verdict is the first diagnosis finding that is
//! not [diagnosis-only](Violation::diagnosis_only).
//!
//! The evaluation visits invariants in the phase order of `validate_relations`
//! (families, path index entries, path index orphans, cycles, semaphores,
//! overlaps) and, within a phase, jobs, entries, semaphores and paths in byte
//! order, except that the forward path-index check visits each job's paths in
//! the order its record stores them: a job listing `z.md` before `a.md` with
//! both entries missing reports `z.md` first, as Bash does. The Bash reference
//! visits records within its first phase in its associative array's hash
//! order, so on a root with several violations the two may report different
//! ones first. Both refuse the root. Diagnosis findings come in this
//! evaluation order, not in the Bash `doctor`'s order (path index, overlaps,
//! families, semaphores).
//!
//! A semaphore's metadata, generation and slots are read only from the exact
//! entries `sem/<name>/meta`, `sem/<name>/gen` and `sem/<name>/slots/<job>`,
//! as `validate_relations` reads them; a bare `sem/<name>` entry names the
//! semaphore and supplies no metadata or generation, as the Bash `doctor`
//! also reads them (git-stunts/locks#213).

#![forbid(
    clippy::arithmetic_side_effects,
    clippy::dbg_macro,
    clippy::exit,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::panic_in_result_fn,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::string_slice,
    clippy::todo,
    clippy::unimplemented,
    clippy::unreachable,
    clippy::unwrap_used
)]

use std::collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry};
use std::fmt;
use std::ops::ControlFlow;

use crate::{LockRecord, ReadError, Record, SemaphoreMeta, SlotRecord, State};

/// The largest integer the Bash reference computes with, `INTEGER_MAX`.
const INTEGER_MAX: u64 = i64::MAX.unsigned_abs();

// ---------------------------------------------------------------- predicates

/// Whether a reservation that expires at `expires` is live at `now`:
/// `expires > now`. Equality is expired (`docs/time.md`).
#[must_use]
pub const fn is_live(expires: u64, now: u64) -> bool {
    expires > now
}

/// The expiry of a lease taken or renewed at `now` for `ttl` seconds:
/// `now + ttl`, or `None` when that passes `INTEGER_MAX`, where `expiry_v`
/// (`lib/025-integers.sh`) fails. A renewal by `extend` sets exactly this,
/// even when it is earlier than the current expiry (`docs/time.md`).
#[must_use]
pub const fn lease_expiry(now: u64, ttl: u64) -> Option<u64> {
    match now.checked_add(ttl) {
        Some(expires) if expires <= INTEGER_MAX => Some(expires),
        _ => None,
    }
}

/// The expiry a supervised renewal (`with --renew`) writes over a lease that
/// expires at `current`, given `expires`, the [`lease_expiry`] of the cycle:
/// `max(current, expires)`, so a renewal never shortens a lease
/// (`docs/decisions/reservation-lifecycle.md`). `None` when `expires` is not
/// later than `current`: the lease already reaches it, and the member has
/// nothing to extend. Unlike `extend`, which sets [`lease_expiry`] exactly.
#[must_use]
pub const fn renewed_expiry(current: u64, expires: u64) -> Option<u64> {
    if expires > current {
        Some(expires)
    } else {
        None
    }
}

/// The largest TTL [`lease_expiry`] accepts at `now`: `INTEGER_MAX - now`,
/// or zero for a clock past `INTEGER_MAX`. The `expiry_v` error names it.
#[must_use]
pub const fn lease_room(now: u64) -> u64 {
    INTEGER_MAX.saturating_sub(now)
}

/// The whole seconds a reservation that expires at `expires` has left at
/// `now`: `expires - now` while it is [live](is_live), and 0 once it has
/// expired, as `sem show` reports a slot's `remaining`.
#[must_use]
pub const fn remaining(expires: u64, now: u64) -> u64 {
    expires.saturating_sub(now)
}

/// The directory keys above a lexical path key, shortest first, as
/// `ancestors_v` (`lib/030-time-refs-records.sh`) lists them: `a/b/c.md` has
/// `a/` and `a/b/`, `a/b/` has `a/`, and `c.md` and `a/` have none.
pub fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    trimmed
        .match_indices('/')
        .filter_map(move |(at, _)| path.get(..=at))
}

/// Whether the lexical key `key` covers `path`: the same key, or a directory
/// key (ending in `/`) that `path` lies under. Unlike the Bash `covers`
/// (`lib/030-time-refs-records.sh`), which asks whether a prefix lies strictly
/// above a path, a key covers itself here.
#[must_use]
pub fn covers(key: &str, path: &str) -> bool {
    key == path || (key.ends_with('/') && path.starts_with(key))
}

/// Whether a child held by `holder` and its parent have the same holder, byte
/// for byte.
#[must_use]
pub fn holders_agree(holder: &str, parent: &LockRecord) -> bool {
    holder == parent.holder()
}

/// Whether following at most `limit` parent edges from `job` returns to `job`:
/// a job that is its own parent needs one edge, and a cycle through `n` jobs
/// needs `n`, so the number of jobs is always a sufficient limit. `parent_of`
/// names the parent of a present job, and `None` for a job with no parent or
/// no record, which ends the chain.
pub fn on_parent_cycle<'a>(
    job: &str,
    parent_of: impl Fn(&str) -> Option<&'a str>,
    limit: usize,
) -> bool {
    let mut current = job;
    for _ in 0..limit {
        match parent_of(current) {
            None => return false,
            Some(parent) if parent == job => return true,
            Some(parent) => current = parent,
        }
    }
    false
}

/// Whether any of `locks` names `job` as its parent: a lock that still has
/// children cannot be replaced.
pub fn has_children<'a>(job: &str, locks: impl IntoIterator<Item = &'a LockRecord>) -> bool {
    locks.into_iter().any(|lock| lock.parent() == Some(job))
}

/// Why a holder may not place a child under a parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FamilyFault {
    /// The parent has no record.
    Missing,
    /// The parent is not live.
    Expired,
    /// The parent has another holder.
    Holder,
}

/// Facts about a present parent. Expiry and holder agreement are independent:
/// one parent can be expired and have a different holder.
struct ParentAssessment {
    expired_at: Option<u64>,
    same_holder: bool,
}

fn assess_parent(holder: &str, parent: Option<&LockRecord>, now: u64) -> Option<ParentAssessment> {
    let parent = parent?;
    let expires = parent.expires();
    Some(ParentAssessment {
        expired_at: (!is_live(expires, now)).then_some(expires),
        same_holder: holders_agree(holder, parent),
    })
}

/// Whether `holder` may hold a child of `parent` at `now`: the parent is
/// present, live and held by the same holder. Relationship validation applies
/// the same assessment but accepts an existing child of an expired parent,
/// because time passes without publication and sweep removes that family.
/// A planner also needs [`on_parent_cycle`] for the chain the child would
/// join and [`has_children`] before replacing a lock that is a parent.
///
/// # Errors
///
/// Returns the first [`FamilyFault`] in the order missing, expired, holder.
pub fn family_admissible(
    holder: &str,
    parent: Option<&LockRecord>,
    now: u64,
) -> Result<(), FamilyFault> {
    let parent = assess_parent(holder, parent, now).ok_or(FamilyFault::Missing)?;
    if parent.expired_at.is_some() {
        return Err(FamilyFault::Expired);
    }
    if !parent.same_holder {
        return Err(FamilyFault::Holder);
    }
    Ok(())
}

/// The number of live slots `slots` hold at `now`, weighted by each record's
/// count, or `None` when the total exceeds `INTEGER_MAX`.
pub fn live_slot_count<'a>(
    slots: impl IntoIterator<Item = &'a SlotRecord>,
    now: u64,
) -> Option<u64> {
    slots
        .into_iter()
        .filter(|slot| is_live(slot.expires(), now))
        .try_fold(0_u64, |live, slot| {
            live.checked_add(slot.weight())
                .filter(|total| *total <= INTEGER_MAX)
        })
}

/// Whether `live` slots fit a semaphore of `capacity`.
#[must_use]
pub const fn within_capacity(live: u64, capacity: u64) -> bool {
    live <= capacity
}

/// Whether `count` more slots fit beside `live` in a semaphore of `capacity`.
#[must_use]
pub const fn has_room(live: u64, count: u64, capacity: u64) -> bool {
    match live.checked_add(count) {
        Some(after) => within_capacity(after, capacity),
        None => false,
    }
}

// ---------------------------------------------------------------- violations

/// One broken relationship between records of a state root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    /// A lock names a parent job that has no record.
    ParentMissing {
        /// The child job.
        job: String,
        /// The parent it names.
        parent: String,
    },
    /// A lock's parent is not live. Diagnosis only: sweep removes the family.
    ParentExpired {
        /// The child job.
        job: String,
        /// The parent job.
        parent: String,
        /// The parent's expiry.
        expires: u64,
    },
    /// A lock's holder differs from its parent's.
    ParentHolder {
        /// The child job.
        job: String,
        /// The parent job.
        parent: String,
    },
    /// A lock's parent chain returns to it.
    FamilyCycle {
        /// A job on the cycle.
        job: String,
    },
    /// A path a lock lists has no `paths/` entry.
    PathIndexMissing {
        /// The job.
        job: String,
        /// The path.
        path: String,
    },
    /// A path a lock lists has a `paths/` entry naming another record.
    PathIndexElsewhere {
        /// The job.
        job: String,
        /// The path.
        path: String,
        /// The object ID the entry names.
        found: String,
    },
    /// A `paths/` entry names a record no `jobs/` entry names.
    PathIndexOrphan {
        /// The entry name, `paths/<hash>`.
        entry: String,
    },
    /// A `paths/` entry names a job's record that lists no path with its hash.
    PathIndexStray {
        /// The entry name, `paths/<hash>`.
        entry: String,
    },
    /// A live path lies under a live directory key of another job.
    PathOverlap {
        /// The job holding the path.
        job: String,
        /// The path.
        path: String,
        /// The directory key above it.
        ancestor: String,
        /// The job holding the directory key.
        owner: String,
    },
    /// A semaphore has entries but no metadata.
    SemaphoreMeta {
        /// The semaphore.
        semaphore: String,
    },
    /// A semaphore has entries but no generation.
    SemaphoreGeneration {
        /// The semaphore.
        semaphore: String,
    },
    /// A semaphore's live slots add up past `INTEGER_MAX`.
    SemaphoreOverflow {
        /// The semaphore.
        semaphore: String,
    },
    /// A semaphore's live slots exceed its capacity.
    SemaphoreCapacity {
        /// The semaphore.
        semaphore: String,
        /// The live slots.
        live: u64,
        /// The capacity.
        capacity: u64,
    },
}

impl Violation {
    /// The Bash `doctor` finding code for this violation.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ParentMissing { .. } => "parent-missing",
            Self::ParentExpired { .. } => "parent-expired",
            Self::ParentHolder { .. } => "parent-holder",
            Self::FamilyCycle { .. } => "family-cycle",
            Self::PathIndexMissing { .. } => "path-ref-missing",
            Self::PathIndexElsewhere { .. } => "path-ref-elsewhere",
            Self::PathIndexOrphan { .. } => "path-ref-orphan",
            Self::PathIndexStray { .. } => "path-ref-stray",
            Self::PathOverlap { .. } => "path-overlap",
            Self::SemaphoreMeta { .. } => "sem-meta",
            Self::SemaphoreGeneration { .. } => "sem-gen",
            Self::SemaphoreOverflow { .. } | Self::SemaphoreCapacity { .. } => "sem-capacity",
        }
    }

    /// Whether only diagnosis reports this violation. The mutation mode
    /// accepts it, as `validate_relations` does.
    #[must_use]
    pub const fn diagnosis_only(&self) -> bool {
        matches!(self, Self::ParentExpired { .. })
    }
}

impl fmt::Display for Violation {
    /// The Bash reference's `store_error` detail from `validate_relations`.
    /// A diagnosis-only violation has no Bash detail; its text says the same
    /// in that form.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ParentMissing { job, parent } => write!(f, "job {job}: missing parent {parent}"),
            Self::ParentExpired {
                job,
                parent,
                expires,
            } => write!(f, "job {job}: parent {parent} expired at {expires}"),
            Self::ParentHolder { job, parent } => {
                write!(f, "job {job}: holder differs from parent {parent}")
            }
            Self::FamilyCycle { job } => write!(f, "job {job}: cycle through parent {job}"),
            Self::PathIndexMissing { job, path } | Self::PathIndexElsewhere { job, path, .. } => {
                write!(
                    f,
                    "job {job}: missing or inconsistent path index for '{path}'"
                )
            }
            Self::PathIndexOrphan { entry } | Self::PathIndexStray { entry } => {
                write!(f, "refs/locks/{entry}: orphan or stray path index")
            }
            Self::PathOverlap {
                job,
                path,
                ancestor,
                owner,
            } => write!(
                f,
                "job {job}: live path '{path}' overlaps '{ancestor}' owned by job {owner}"
            ),
            Self::SemaphoreMeta { semaphore } => {
                write!(f, "semaphore {semaphore}: missing capacity metadata")
            }
            Self::SemaphoreGeneration { semaphore } => {
                write!(f, "semaphore {semaphore}: missing generation")
            }
            Self::SemaphoreOverflow { semaphore } => {
                write!(f, "semaphore {semaphore}: live slot count overflows")
            }
            Self::SemaphoreCapacity { semaphore, .. } => {
                write!(f, "semaphore {semaphore}: live slots exceed capacity")
            }
        }
    }
}

// ---------------------------------------------------------------- evaluation

/// The entries of one semaphore.
#[derive(Default)]
struct Semaphore<'a> {
    meta: Option<&'a SemaphoreMeta>,
    generation: bool,
    slots: Vec<&'a SlotRecord>,
}

enum ParentVisit {
    OnChain(usize),
    Finished,
    CycleMember,
}

/// A state root's records, keyed for the relationship checks.
struct Index<'a> {
    /// `jobs/` records by the entry's job.
    locks: BTreeMap<&'a str, &'a LockRecord>,
    /// The object ID each `paths/` entry names, by entry name.
    paths: BTreeMap<String, &'a str>,
    /// Semaphores by name.
    semaphores: BTreeMap<String, Semaphore<'a>>,
}

impl<'a> Index<'a> {
    fn new(state: &'a State) -> Self {
        let mut index = Self {
            locks: BTreeMap::new(),
            paths: BTreeMap::new(),
            semaphores: BTreeMap::new(),
        };
        for entry in &state.entries {
            let name = String::from_utf8_lossy(&entry.name);
            if let Some(rest) = name.strip_prefix("sem/") {
                // A bare `sem/<name>` names the semaphore and supplies no metadata or generation.
                let (semaphore, role) = rest.split_once('/').unwrap_or((rest, ""));
                let semaphore = index.semaphores.entry(semaphore.to_owned()).or_default();
                match &entry.record {
                    Record::SemaphoreMeta(meta) if role == "meta" => semaphore.meta = Some(meta),
                    Record::Slot(slot) if role.starts_with("slots/") => {
                        semaphore.slots.push(slot);
                    }
                    Record::Opaque(_) if role == "gen" => semaphore.generation = true,
                    _ => {}
                }
            } else if let Record::Lock(lock) = &entry.record {
                if name.starts_with("jobs/") {
                    // Keyed by the entry's job, as the Bash reference keys
                    // jobs by ref. A decoded root's records repeat it; a
                    // diagnosed one may hold a record naming another job.
                    let job = std::str::from_utf8(&entry.name)
                        .ok()
                        .and_then(|name| name.strip_prefix("jobs/"))
                        .unwrap_or_else(|| lock.job());
                    index.locks.insert(job, lock);
                } else {
                    index.paths.insert(name.into_owned(), lock.raw().oid());
                }
            }
        }
        index
    }
}

/// Where a phase hands each violation; breaking stops the evaluation.
type Report<'r> = &'r mut dyn FnMut(Violation) -> ControlFlow<Violation>;

/// Evaluate every relationship of `state` at `now`, handing each violation to
/// `report` and stopping when it breaks. Both modes run this one function.
fn evaluate(
    state: &State,
    now: u64,
    path_hash: &dyn Fn(&str) -> String,
    report: Report<'_>,
) -> ControlFlow<Violation> {
    let index = Index::new(state);
    index.families(now, report)?;
    index.path_index(path_hash, report)?;
    index.cycles(report)?;
    index.semaphores(now, report)?;
    index.overlaps(now, report)
}

impl Index<'_> {
    /// The parent exists and has the same holder; an expired parent is
    /// reported to diagnosis only.
    fn families(&self, now: u64, report: Report<'_>) -> ControlFlow<Violation> {
        for (job, lock) in &self.locks {
            let Some(parent) = lock.parent() else {
                continue;
            };
            let Some(assessment) =
                assess_parent(lock.holder(), self.locks.get(parent).copied(), now)
            else {
                report(Violation::ParentMissing {
                    job: (*job).to_owned(),
                    parent: parent.to_owned(),
                })?;
                continue;
            };
            if let Some(expires) = assessment.expired_at {
                report(Violation::ParentExpired {
                    job: (*job).to_owned(),
                    parent: parent.to_owned(),
                    expires,
                })?;
            }
            if !assessment.same_holder {
                report(Violation::ParentHolder {
                    job: (*job).to_owned(),
                    parent: parent.to_owned(),
                })?;
            }
        }
        ControlFlow::Continue(())
    }

    /// Every path a lock lists has a `paths/` entry naming the lock's record,
    /// and every `paths/` entry is one a lock's record lists.
    fn path_index(
        &self,
        path_hash: &dyn Fn(&str) -> String,
        report: Report<'_>,
    ) -> ControlFlow<Violation> {
        let mut expected = BTreeSet::new();
        for (job, lock) in &self.locks {
            let oid = lock.raw().oid();
            for path in lock.paths() {
                let entry = format!("paths/{}", path_hash(path));
                match self.paths.get(&entry) {
                    None => report(Violation::PathIndexMissing {
                        job: (*job).to_owned(),
                        path: path.clone(),
                    })?,
                    Some(found) if *found != oid => report(Violation::PathIndexElsewhere {
                        job: (*job).to_owned(),
                        path: path.clone(),
                        found: (*found).to_owned(),
                    })?,
                    Some(_) => {}
                }
                expected.insert((entry, oid));
            }
        }
        let job_records: BTreeSet<&str> =
            self.locks.values().map(|lock| lock.raw().oid()).collect();
        for (entry, oid) in &self.paths {
            if !expected.contains(&(entry.clone(), *oid)) {
                report(if job_records.contains(oid) {
                    Violation::PathIndexStray {
                        entry: entry.clone(),
                    }
                } else {
                    Violation::PathIndexOrphan {
                        entry: entry.clone(),
                    }
                })?;
            }
        }
        ControlFlow::Continue(())
    }

    /// Walk each parent chain once, then report the cycle members in byte order.
    fn cycles(&self, report: Report<'_>) -> ControlFlow<Violation> {
        let parents = self
            .locks
            .iter()
            .filter_map(|(&job, lock)| lock.parent().map(|parent| (job, parent)))
            .collect::<HashMap<_, _>>();
        let mut visits = HashMap::with_capacity(self.locks.len());
        let mut chain = Vec::new();

        for &job in self.locks.keys() {
            let mut current = Some(job);
            let mut cycle_start = None;
            while let Some(job) = current {
                match visits.entry(job) {
                    Entry::Occupied(visit) => {
                        if let ParentVisit::OnChain(start) = visit.get() {
                            cycle_start = Some(*start);
                        }
                        break;
                    }
                    Entry::Vacant(visit) => {
                        visit.insert(ParentVisit::OnChain(chain.len()));
                        chain.push(job);
                        current = Self::parent_of(&parents, job);
                    }
                }
            }
            // Only the suffix after re-entering the current chain is on a cycle.
            for (offset, job) in chain.drain(..).enumerate() {
                let visit = if cycle_start.is_some_and(|start| offset >= start) {
                    ParentVisit::CycleMember
                } else {
                    ParentVisit::Finished
                };
                visits.insert(job, visit);
            }
        }

        // Report in byte order regardless of where a walk entered a cycle.
        for &job in self.locks.keys() {
            if matches!(visits.get(job), Some(ParentVisit::CycleMember)) {
                report(Violation::FamilyCycle {
                    job: job.to_owned(),
                })?;
            }
        }
        ControlFlow::Continue(())
    }

    fn parent_of<'a>(parents: &HashMap<&str, &'a str>, job: &str) -> Option<&'a str> {
        #[cfg(test)]
        cycle_tests::PARENT_LOOKUPS.with(|count| count.set(count.get().saturating_add(1)));
        parents.get(job).copied()
    }

    /// Every semaphore has metadata and a generation, and its live slots fit.
    fn semaphores(&self, now: u64, report: Report<'_>) -> ControlFlow<Violation> {
        for (name, semaphore) in &self.semaphores {
            if semaphore.meta.is_none() {
                report(Violation::SemaphoreMeta {
                    semaphore: name.clone(),
                })?;
            }
            if !semaphore.generation {
                report(Violation::SemaphoreGeneration {
                    semaphore: name.clone(),
                })?;
            }
            match live_slot_count(semaphore.slots.iter().copied(), now) {
                None => report(Violation::SemaphoreOverflow {
                    semaphore: name.clone(),
                })?,
                Some(live) => {
                    if let Some(meta) = semaphore.meta
                        && !within_capacity(live, meta.capacity())
                    {
                        report(Violation::SemaphoreCapacity {
                            semaphore: name.clone(),
                            live,
                            capacity: meta.capacity(),
                        })?;
                    }
                }
            }
        }
        ControlFlow::Continue(())
    }

    /// Live paths of different jobs do not overlap. As `check_path_overlaps`
    /// does, a path two live jobs list goes to the later job; the path index
    /// check has already refused that root.
    fn overlaps(&self, now: u64, report: Report<'_>) -> ControlFlow<Violation> {
        let mut active: BTreeMap<&str, &str> = BTreeMap::new();
        for (job, lock) in &self.locks {
            if is_live(lock.expires(), now) {
                for path in lock.paths() {
                    active.insert(path, job);
                }
            }
        }
        for (path, job) in &active {
            for ancestor in ancestors(path) {
                if let Some(owner) = active.get(ancestor)
                    && owner != job
                {
                    report(Violation::PathOverlap {
                        job: (*job).to_owned(),
                        path: (*path).to_owned(),
                        ancestor: ancestor.to_owned(),
                        owner: (*owner).to_owned(),
                    })?;
                }
            }
        }
        ControlFlow::Continue(())
    }
}

/// The mutation mode: check every relationship between the records of
/// `state` at `now`, as `validate_relations` does before a writer plans.
/// `path_hash` must return, for a stored path, the lowercase hexadecimal
/// object ID of a blob holding exactly the path's bytes in the store's hash
/// format (`git hash-object --stdin`, as `path_ref` computes it): the name of
/// the path's `paths/` entry. It is called at most once per listed path.
///
/// # Errors
///
/// Returns [`ReadError::Relation`] with the first violation that is not
/// [diagnosis-only](Violation::diagnosis_only).
pub fn validate_relations(
    state: &State,
    now: u64,
    path_hash: impl Fn(&str) -> String,
) -> Result<(), ReadError> {
    let mut first = |violation: Violation| {
        if violation.diagnosis_only() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(violation)
        }
    };
    match evaluate(state, now, &path_hash, &mut first) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(violation) => Err(ReadError::Relation(violation)),
    }
}

/// The diagnosis mode: every relationship violation between the records of
/// `state` at `now`, in evaluation order, including the
/// [diagnosis-only](Violation::diagnosis_only) ones. `path_hash` is as for
/// [`validate_relations`].
#[must_use]
pub fn diagnose_relations(
    state: &State,
    now: u64,
    path_hash: impl Fn(&str) -> String,
) -> Vec<Violation> {
    let mut found = Vec::new();
    let mut collect = |violation: Violation| {
        found.push(violation);
        ControlFlow::Continue(())
    };
    // `collect` never breaks, so every violation is in `found`.
    let _ = evaluate(state, now, &path_hash, &mut collect);
    found
}

#[cfg(test)]
mod cycle_tests {
    use std::cell::Cell;

    use super::{Record, State, diagnose_relations, validate_relations};
    use crate::decode::{RecordProblem, StateEntry, lock_record};

    thread_local! {
        pub(super) static PARENT_LOOKUPS: Cell<usize> = const { Cell::new(0) };
    }

    fn chain_state(jobs: usize) -> Result<State, RecordProblem> {
        let mut state = State::default();
        let mut parent = String::new();
        for index in 0..jobs {
            let job = format!("job-{index:05}");
            let path = format!("{job}.md");
            let bytes = format!(
                "schema: git-locks/1\njob: {job}\nholder: h\nclaimed: 1\nexpires: 100\nacquisition: a\n{parent}paths:\n{path}"
            );
            let lock = lock_record(format!("{index:040x}"), bytes.into_bytes())?;
            state.entries.extend([
                StateEntry {
                    name: format!("jobs/{job}").into_bytes(),
                    record: Record::Lock(lock.clone()),
                },
                StateEntry {
                    name: format!("paths/{path}").into_bytes(),
                    record: Record::Lock(lock),
                },
            ]);
            parent = format!("parent: {job}\n");
        }
        Ok(state)
    }

    #[test]
    fn both_relationship_modes_follow_a_long_parent_chain_once() {
        const JOBS: usize = 10_000;
        let state = chain_state(JOBS);
        assert!(state.is_ok(), "invalid chain fixture: {state:?}");
        let Ok(state) = state else {
            return;
        };

        PARENT_LOOKUPS.with(|count| count.set(0));
        assert!(validate_relations(&state, 10, str::to_owned).is_ok());
        let mutation = PARENT_LOOKUPS.with(|count| count.replace(0));
        assert!(diagnose_relations(&state, 10, str::to_owned).is_empty());
        let diagnosis = PARENT_LOOKUPS.with(|count| count.replace(0));

        assert_eq!(
            [mutation, diagnosis],
            [JOBS, JOBS],
            "parent lookups by mode"
        );
    }
}
