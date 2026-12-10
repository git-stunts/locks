//! Claim and batch planning: pure functions from one decoded [`State`] and
//! the requested claims to a transition [`Plan`] and one [`Decision`] per
//! claim. A refusal is a decision, not an error; nothing here prints, exits or
//! runs Git.
//!
//! Follows `plan_claim` and `plan_family` (`lib/090-claim-planning.sh`),
//! `bump_parent`, `plan_terminate` and `record_text` (`lib/080-families.sh`)
//! and `plan_batch` (`lib/100-batch.sh`), in their order, so a claim gets the
//! refusals the Bash reference prints, in its order. Liveness, coverage and
//! family admissibility are decided by the predicates module. The caller
//! supplies the clock, each claim's expiry and acquisition identifier, and the
//! store's blob hash, so planning is deterministic. The planner names only
//! items of the decode, plan and predicates modules, `std::collections`,
//! `std::fmt`, `std::slice::from_ref` and `std::error::Error`; Rust cannot
//! forbid one module from naming another's public items, so an allow-list test
//! in `tests/claim.rs` enforces it.
//!
//! A request's paths are planned once each, in byte order, as `sort -u` under
//! `LC_ALL=C` orders them. One order differs from Bash: a claim whose path
//! overlaps several paths of earlier claims of the batch lists those
//! duplicates in byte order of the earlier path, where Bash lists them in its
//! associative array's hash order.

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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::decode::lock_record;
use crate::{
    After, FamilyFault, LOCK_SCHEMA, LockRecord, Plan, PlanConflict, Record, RecordProblem, State,
    ancestors, covers, family_admissible, has_children, holders_agree, is_live, on_parent_cycle,
};

/// The largest family generation, `INTEGER_MAX`; a parent there admits no child.
const FAMILY_MAX: u64 = i64::MAX.unsigned_abs();

/// One claim, already parsed and normalized (git-stunts/locks#68).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimRequest {
    /// The job ID.
    pub job: String,
    /// The holder, one UTF-8 line.
    pub holder: String,
    /// The expiry the caller computed from the clock and the TTL.
    pub expires: u64,
    /// The parent job, if any.
    pub parent: Option<String>,
    /// The note, if any.
    pub note: Option<String>,
    /// A fresh acquisition identifier for the new record.
    pub acquisition: String,
    /// The normalized paths; repeats are planned once.
    pub paths: Vec<String>,
}

/// Why a parent rule refuses a claim: the `detail` of a Bash `parent` refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentDetail {
    /// The proposed ancestry returns to the claiming job.
    Cycle,
    /// The claim would replace a lock that is still some lock's parent.
    Descendants,
    /// The parent has another holder.
    Holder,
    /// The parent has no record.
    Missing,
    /// The parent is not live.
    Expired,
}

impl ParentDetail {
    /// The refusal's `detail` text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "cycle",
            Self::Descendants => "descendants",
            Self::Holder => "holder",
            Self::Missing => "missing",
            Self::Expired => "expired",
        }
    }
}

/// One reason a claim is refused; each is one Bash refusal line
/// (`lib/070-refusals.sh`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A live lock of another job holds `path`: the path itself, a prefix
    /// above it, or (for a prefix) a path under it.
    Held {
        /// The requested path.
        path: String,
        /// The holder of the lock in the way.
        holder: String,
        /// Its note, if any.
        note: Option<String>,
        /// Its job.
        job: String,
        /// The lock's own path when it differs from `path`.
        via: Option<String>,
        /// Its expiry.
        expires: u64,
    },
    /// The path is claimed twice in one plan, or (`via`) another record of
    /// the batch covers it or lies under it.
    Duplicate {
        /// The requested path.
        path: String,
        /// The other record's path.
        via: Option<String>,
    },
    /// A parent rule refuses the claim.
    Parent {
        /// The claiming job.
        job: String,
        /// The parent named; the claiming job itself for `descendants`.
        parent: String,
        /// Which rule.
        detail: ParentDetail,
    },
}

/// What a claim would be granted: the fields of the Bash `claimed` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The job ID.
    pub job: String,
    /// The holder.
    pub holder: String,
    /// The note, if any.
    pub note: Option<String>,
    /// The claim time: the planning clock.
    pub claimed: u64,
    /// The expiry.
    pub expires: u64,
    /// The parent, if any.
    pub parent: Option<String>,
    /// The paths in planned order.
    pub paths: Vec<String>,
    /// The object ID of the new record, or a temporary name when planning
    /// with [`plan_batch_deferred`].
    pub record: String,
    /// The acquisition identifier.
    pub acquisition: String,
}

/// The decision about one claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The claim is admissible. It is granted only when every claim of its
    /// batch is.
    Granted(Grant),
    /// The claim is refused, for each reason in the Bash reference's order.
    Refused(Vec<Refusal>),
}

/// A planned claim or batch: the plan, a decision per claim, and the record
/// blobs the plan writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// The transitions to publish. Empty when any claim is refused: a batch
    /// is all or nothing.
    pub plan: Plan,
    /// One decision per requested claim, in request order.
    pub decisions: Vec<Decision>,
    /// The bytes of every blob a planned write names, keyed by its object ID
    /// or temporary name (see [`plan_batch_deferred`]). Empty for a refusal.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

impl Planned {
    /// Whether every claim is granted.
    #[must_use]
    pub fn granted(&self) -> bool {
        self.decisions
            .iter()
            .all(|decision| matches!(decision, Decision::Granted(_)))
    }
}

/// Why planning stopped without decisions. Each is an error of the whole
/// command, not a refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// Two statements about one entry contradict each other, as `fail
    /// "${PLAN_CONFLICT}"` reports; a batch naming one job twice ends here.
    Conflict(PlanConflict),
    /// A parent's family generation is already `INTEGER_MAX`.
    FamilyExhausted(String),
    /// The new record of a claim breaks a record rule.
    Record {
        /// The claiming job.
        job: String,
        /// What is wrong.
        problem: RecordProblem,
    },
}

impl From<PlanConflict> for PlanError {
    fn from(conflict: PlanConflict) -> Self {
        Self::Conflict(conflict)
    }
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Conflict(conflict) => write!(f, "{conflict}"),
            Self::FamilyExhausted(job) => {
                write!(f, "parent {job}: family generation is exhausted")
            }
            Self::Record { job, problem } => write!(f, "job {job}: new record: {problem}"),
        }
    }
}

impl std::error::Error for PlanError {}

/// Plan one claim against `state` at `now`. `hash` returns the store's blob
/// object ID for some bytes (`git hash-object --stdin`): it names new record
/// blobs and, applied to a path's bytes, its `paths/` and `dirs/` entries.
/// `state` is a root that passed [`crate::validate_relations`].
///
/// # Errors
///
/// Returns a [`PlanError`] when the plan contradicts itself, a parent's
/// family generation is exhausted, or the new record is invalid.
pub fn plan_claim(
    state: &State,
    request: &ClaimRequest,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<Planned, PlanError> {
    plan_batch(state, std::slice::from_ref(request), now, hash)
}

/// Plan every claim of a batch against one `state`, in order, each seeing the
/// claims before it. Every claim gets a decision; the plan is empty unless
/// every claim is granted. `hash` is as for [`plan_claim`].
///
/// # Errors
///
/// As [`plan_claim`], for the first claim that fails.
pub fn plan_batch(
    state: &State,
    requests: &[ClaimRequest],
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<Planned, PlanError> {
    plan_batch_with_blob_names(state, requests, now, &hash, &mut |bytes| hash(bytes))
}

/// Plan every claim using temporary names for record blobs. `hash_path` names
/// only path keys. Before publication, resolve the temporary names in the
/// plan and its grants to the Git object IDs returned when writing the blobs.
///
/// # Errors
///
/// As [`plan_batch`], for the first claim that fails.
pub fn plan_batch_deferred(
    state: &State,
    requests: &[ClaimRequest],
    now: u64,
    hash_path: &dyn Fn(&[u8]) -> String,
) -> Result<Planned, PlanError> {
    let mut names = BTreeMap::new();
    plan_batch_with_blob_names(state, requests, now, hash_path, &mut |bytes| {
        let next = names.len();
        names
            .entry(bytes.to_vec())
            .or_insert_with(|| format!("pending:{next}"))
            .clone()
    })
}

fn plan_batch_with_blob_names(
    state: &State,
    requests: &[ClaimRequest],
    now: u64,
    hash: &dyn Fn(&[u8]) -> String,
    name_blob: &mut dyn FnMut(&[u8]) -> String,
) -> Result<Planned, PlanError> {
    let mut batch = Batch {
        view: View::new(state),
        now,
        hash,
        name_blob,
        plan: Plan::new(state.root.clone()),
        blobs: BTreeMap::new(),
        planned: BTreeMap::new(),
        paths: BTreeMap::new(),
        bumped: BTreeSet::new(),
    };
    let mut decisions = Vec::with_capacity(requests.len());
    for request in requests {
        decisions.push(batch.claim(request)?);
    }
    let mut planned = Planned {
        plan: batch.plan,
        decisions,
        blobs: batch.blobs,
    };
    if !planned.granted() {
        planned.plan = Plan::new(state.root.clone());
        planned.blobs.clear();
    }
    Ok(planned)
}

/// The record text `record_text` writes, with the newline `write_blob` adds.
pub(crate) fn record_text(record: &NewRecord<'_>) -> Vec<u8> {
    let mut lines = vec![
        format!("schema: {LOCK_SCHEMA}"),
        format!("job: {}", record.job),
        format!("holder: {}", record.holder),
        format!("claimed: {}", record.claimed),
        format!("expires: {}", record.expires),
    ];
    lines.extend(record.parent.map(|parent| format!("parent: {parent}")));
    lines.push(format!("family: {}", record.family));
    lines.push(format!("acquisition: {}", record.acquisition));
    lines.extend(record.note.map(|note| format!("note: {note}")));
    lines.push("paths:".to_owned());
    lines.extend(record.paths.iter().cloned());
    let mut text = lines.join("\n");
    text.push('\n');
    text.into_bytes()
}

/// The fields of a record to write.
pub(crate) struct NewRecord<'r> {
    pub(crate) job: &'r str,
    pub(crate) holder: &'r str,
    pub(crate) claimed: u64,
    pub(crate) expires: u64,
    pub(crate) parent: Option<&'r str>,
    pub(crate) family: u64,
    pub(crate) acquisition: &'r str,
    pub(crate) note: Option<&'r str>,
    pub(crate) paths: &'r [String],
}

/// A state root's entries, by name, and its `jobs/` records, by job.
pub(crate) struct View<'s> {
    entries: BTreeMap<&'s [u8], &'s Record>,
    pub(crate) jobs: BTreeMap<&'s str, &'s LockRecord>,
}

impl<'s> View<'s> {
    pub(crate) fn new(state: &'s State) -> Self {
        let mut view = Self {
            entries: BTreeMap::new(),
            jobs: BTreeMap::new(),
        };
        for entry in &state.entries {
            view.entries.insert(&entry.name, &entry.record);
            if let Record::Lock(lock) = &entry.record
                && entry.name.starts_with(b"jobs/")
            {
                view.jobs.insert(lock.job(), lock);
            }
        }
        view
    }

    /// The object ID `entry` names, or `None` when it is absent.
    pub(crate) fn oid(&self, entry: &[u8]) -> Option<&'s str> {
        self.entries.get(entry).map(|record| record.raw().oid())
    }

    /// The lock record `entry` names, if it names one.
    fn lock(&self, entry: &[u8]) -> Option<&'s LockRecord> {
        match self.entries.get(entry) {
            Some(Record::Lock(lock)) => Some(lock),
            _ => None,
        }
    }
}

/// The planning state of one batch: `BATCH_JOBS`, `BATCH_HOLDER`,
/// `BATCH_PARENT`, `BUMPED` and `BATCH_PATH` of the Bash reference.
struct Batch<'s, 'h> {
    view: View<'s>,
    now: u64,
    hash: &'h dyn Fn(&[u8]) -> String,
    name_blob: &'h mut dyn FnMut(&[u8]) -> String,
    plan: Plan,
    blobs: BTreeMap<String, Vec<u8>>,
    /// The record each claim planned so far writes, by job.
    planned: BTreeMap<String, LockRecord>,
    /// Each path planned so far, with the job claiming it.
    paths: BTreeMap<String, String>,
    /// Parents whose family generation this batch already moves.
    bumped: BTreeSet<String>,
}

pub(crate) fn job_entry(job: &str) -> Vec<u8> {
    format!("jobs/{job}").into_bytes()
}

/// The `paths/` entry of `path`, named by `hash` applied to its bytes.
pub(crate) fn path_entry(hash: &dyn Fn(&[u8]) -> String, path: &str) -> Vec<u8> {
    format!("paths/{}", hash(path.as_bytes())).into_bytes()
}

/// `descendants`: every stored job whose parent chain reaches `job`, without
/// `job` itself, in byte order.
pub(crate) fn descendants<'s>(view: &View<'s>, job: &str) -> BTreeSet<&'s str> {
    let mut family: BTreeSet<&str> = BTreeSet::from([job]);
    let mut found: BTreeSet<&'s str> = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for (&child, lock) in &view.jobs {
            if !family.contains(child)
                && lock.parent().is_some_and(|parent| family.contains(parent))
            {
                family.insert(child);
                found.insert(child);
                changed = true;
            }
        }
    }
    found
}

/// `plan_delete_job`: delete a stored job's entry and the path entries that
/// name its record. Returns how many path entries it deletes.
pub(crate) fn delete_job(
    view: &View<'_>,
    plan: &mut Plan,
    hash: &dyn Fn(&[u8]) -> String,
    job: &str,
) -> Result<usize, PlanConflict> {
    let Some(lock) = view.jobs.get(job).copied() else {
        return Ok(0);
    };
    let oid = lock.raw().oid();
    plan.set(&job_entry(job), Some(oid), After::Delete)?;
    let mut deleted = BTreeSet::new();
    for path in lock.paths() {
        let entry = path_entry(hash, path);
        if view.oid(&entry) == Some(oid) {
            plan.set(&entry, Some(oid), After::Delete)?;
            deleted.insert(entry);
        }
    }
    Ok(deleted.len())
}

fn held(path: &str, lock: &LockRecord, via: Option<&str>) -> Refusal {
    Refusal::Held {
        path: path.to_owned(),
        holder: lock.holder().to_owned(),
        note: lock.note().map(str::to_owned),
        job: lock.job().to_owned(),
        via: via.map(str::to_owned),
        expires: lock.expires(),
    }
}

fn evict<'s>(evicted: &mut Vec<&'s str>, job: &'s str) {
    if !evicted.contains(&job) {
        evicted.push(job);
    }
}

impl<'s> Batch<'s, '_> {
    fn path_entry(&self, path: &str) -> Vec<u8> {
        path_entry(self.hash, path)
    }

    fn dir_entry(&self, path: &str) -> Vec<u8> {
        format!("dirs/{}", (self.hash)(path.as_bytes())).into_bytes()
    }

    /// Whether this batch already plans a change, not a verify, of `entry`.
    fn changes(&self, entry: &[u8]) -> bool {
        self.plan
            .transition(entry)
            .is_some_and(|transition| transition.after != After::Verify)
    }

    /// Stage `bytes` as a planned blob and return its name.
    fn blob(&mut self, bytes: Vec<u8>) -> String {
        let oid = (self.name_blob)(&bytes);
        self.blobs.insert(oid.clone(), bytes);
        oid
    }

    /// The parent of `job` as this batch would leave it.
    fn parent_of(&self, job: &str) -> Option<&str> {
        match self.planned.get(job) {
            Some(record) => record.parent(),
            None => self.view.jobs.get(job).and_then(|lock| lock.parent()),
        }
    }

    /// `plan_family`: verify the proposed ancestry, and refuse a cycle through
    /// it or the replacement of a lock that still has children.
    fn family(&mut self, job: &str, parent: Option<&str>) -> Result<Option<Refusal>, PlanError> {
        let mut seen = vec![job.to_owned()];
        let mut ancestor = parent.map(str::to_owned);
        while let Some(current) = ancestor.take() {
            if seen.contains(&current) {
                break;
            }
            if let Some(record) = self.planned.get(&current) {
                ancestor = record.parent().map(str::to_owned);
            } else {
                // Ancestry decisions must survive concurrent reparenting of
                // any ancestor, so every stored ancestor is verified.
                let entry = job_entry(&current);
                self.plan
                    .set(&entry, self.view.oid(&entry), After::Verify)?;
                ancestor = self
                    .view
                    .jobs
                    .get(current.as_str())
                    .and_then(|lock| lock.parent())
                    .map(str::to_owned);
            }
            seen.push(current);
        }
        let limit = self
            .view
            .jobs
            .len()
            .saturating_add(self.planned.len())
            .saturating_add(1);
        let proposed = |of: &str| {
            if of == job {
                parent
            } else {
                self.parent_of(of)
            }
        };
        if let Some(parent) = parent
            && on_parent_cycle(job, proposed, limit)
        {
            return Ok(Some(Refusal::Parent {
                job: job.to_owned(),
                parent: parent.to_owned(),
                detail: ParentDetail::Cycle,
            }));
        }
        if has_children(job, self.view.jobs.values().copied())
            || has_children(job, self.planned.values())
        {
            return Ok(Some(Refusal::Parent {
                job: job.to_owned(),
                parent: job.to_owned(),
                detail: ParentDetail::Descendants,
            }));
        }
        Ok(None)
    }

    /// The parent rules for a parent planned earlier in this batch or stored,
    /// and the family generation move of a stored parent.
    fn parent(
        &mut self,
        request: &ClaimRequest,
        parent: &str,
    ) -> Result<Option<Refusal>, PlanError> {
        let refuse = |detail| {
            Some(Refusal::Parent {
                job: request.job.clone(),
                parent: parent.to_owned(),
                detail,
            })
        };
        if let Some(record) = self.planned.get(parent) {
            if holders_agree(&request.holder, record) {
                return Ok(None);
            }
            return Ok(refuse(ParentDetail::Holder));
        }
        let stored = self.view.jobs.get(parent).copied();
        match family_admissible(&request.holder, stored, self.now) {
            Err(FamilyFault::Missing) => return Ok(refuse(ParentDetail::Missing)),
            Err(FamilyFault::Expired) => return Ok(refuse(ParentDetail::Expired)),
            Err(FamilyFault::Holder) => return Ok(refuse(ParentDetail::Holder)),
            Ok(()) => {}
        }
        if let Some(stored) = stored
            && self.bumped.insert(parent.to_owned())
        {
            self.bump(stored)?;
        }
        Ok(None)
    }

    /// `bump_parent`: rewrite the parent's record with its family generation
    /// moved by one, on its job entry and the path entries that name it.
    fn bump(&mut self, parent: &LockRecord) -> Result<(), PlanError> {
        let family = parent
            .family()
            .checked_add(1)
            .filter(|family| *family <= FAMILY_MAX)
            .ok_or_else(|| PlanError::FamilyExhausted(parent.job().to_owned()))?;
        let bytes = record_text(&NewRecord {
            job: parent.job(),
            holder: parent.holder(),
            claimed: parent.claimed(),
            expires: parent.expires(),
            parent: parent.parent(),
            family,
            acquisition: parent.acquisition().as_str(),
            note: parent.note(),
            paths: parent.paths(),
        });
        let new = self.blob(bytes);
        let old = parent.raw().oid();
        self.plan.set(
            &job_entry(parent.job()),
            Some(old),
            After::Write(new.clone()),
        )?;
        for path in parent.paths() {
            let entry = self.path_entry(path);
            if self.view.oid(&entry) == Some(old) {
                self.plan
                    .set(&entry, Some(old), After::Write(new.clone()))?;
            }
        }
        Ok(())
    }

    /// `plan_terminate`: delete a stored job and every stored descendant, the
    /// descendants in byte order.
    fn terminate(&mut self, job: &str) -> Result<(), PlanError> {
        delete_job(&self.view, &mut self.plan, self.hash, job)?;
        for descendant in descendants(&self.view, job) {
            delete_job(&self.view, &mut self.plan, self.hash, descendant)?;
        }
        Ok(())
    }

    /// `plan_claim` for one request.
    fn claim(&mut self, request: &ClaimRequest) -> Result<Decision, PlanError> {
        let job = request.job.as_str();
        let wanted: Vec<String> = request
            .paths
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut refusals = Vec::new();

        // Overlap with paths planned earlier in this batch, which the
        // snapshot cannot show, between different jobs only.
        for path in &wanted {
            for (other, owner) in &self.paths {
                if owner != job && other != path && (covers(other, path) || covers(path, other)) {
                    refusals.push(Refusal::Duplicate {
                        path: path.clone(),
                        via: Some(other.clone()),
                    });
                }
            }
        }
        for path in &wanted {
            self.paths.insert(path.clone(), job.to_owned());
        }

        let parent = request.parent.as_deref();
        if let Some(refusal) = self.family(job, parent)? {
            refusals.push(refusal);
            return Ok(Decision::Refused(refusals));
        }
        if let Some(parent) = parent
            && let Some(refusal) = self.parent(request, parent)?
        {
            refusals.push(refusal);
            return Ok(Decision::Refused(refusals));
        }

        let old = self.view.jobs.get(job).copied();
        let bytes = record_text(&NewRecord {
            job,
            holder: &request.holder,
            claimed: self.now,
            expires: request.expires,
            parent,
            family: old.map_or(0, LockRecord::family),
            acquisition: &request.acquisition,
            note: request.note.as_deref(),
            paths: &wanted,
        });
        let new = self.blob(bytes.clone());
        let record = lock_record(new.clone(), bytes).map_err(|problem| PlanError::Record {
            job: job.to_owned(),
            problem,
        })?;
        let evicted = self.conflicts(job, &wanted, &new, &mut refusals)?;
        self.take(job, &wanted, old, &new, &evicted)?;

        self.planned.insert(job.to_owned(), record);
        if !refusals.is_empty() {
            return Ok(Decision::Refused(refusals));
        }
        Ok(Decision::Granted(Grant {
            job: job.to_owned(),
            holder: request.holder.clone(),
            note: request.note.clone(),
            claimed: self.now,
            expires: request.expires,
            parent: request.parent.clone(),
            paths: wanted,
            record: new,
            acquisition: request.acquisition.clone(),
        }))
    }

    /// Plan the wanted paths and refuse what is in their way: each path is
    /// free, the job's own, expired (evicted) or held; so is each prefix above
    /// it and each stored path under a wanted prefix. Returns the jobs to
    /// evict, in the order found.
    fn conflicts(
        &mut self,
        job: &str,
        wanted: &[String],
        new: &str,
        refusals: &mut Vec<Refusal>,
    ) -> Result<Vec<&'s str>, PlanError> {
        let write = || After::Write(new.to_owned());
        let mut evicted: Vec<&'s str> = Vec::new();
        for path in wanted {
            let entry = self.path_entry(path);
            let Some(current) = self.view.lock(&entry) else {
                if self.changes(&entry) || self.plan.set(&entry, None, write()).is_err() {
                    refusals.push(Refusal::Duplicate {
                        path: path.clone(),
                        via: None,
                    });
                }
                continue;
            };
            if current.job() == job {
                if self
                    .plan
                    .set(&entry, Some(current.raw().oid()), write())
                    .is_err()
                {
                    refusals.push(Refusal::Duplicate {
                        path: path.clone(),
                        via: None,
                    });
                }
            } else if is_live(current.expires(), self.now) {
                refusals.push(held(path, current, None));
            } else {
                evict(&mut evicted, current.job());
            }
        }

        // The prefixes above each wanted path: absent (verified), the job's
        // own, expired (evicted), or another job's live lock.
        for path in wanted {
            for ancestor in ancestors(path) {
                if wanted.iter().any(|other| other == ancestor) {
                    continue;
                }
                let entry = self.path_entry(ancestor);
                match self.view.lock(&entry) {
                    None => self.plan.set(&entry, None, After::Verify)?,
                    Some(current) if current.job() == job => {}
                    Some(current) if is_live(current.expires(), self.now) => {
                        refusals.push(held(path, current, Some(ancestor)));
                    }
                    Some(current) => evict(&mut evicted, current.job()),
                }
            }
        }

        // The stored paths under each wanted prefix: another job's live lock
        // covers the prefix; an expired one is evicted. One path decides.
        for prefix in wanted.iter().filter(|path| path.ends_with('/')) {
            for (other, lock) in &self.view.jobs {
                if *other == job {
                    continue;
                }
                let Some(under) = lock
                    .paths()
                    .iter()
                    .find(|path| *path != prefix && covers(prefix, path))
                else {
                    continue;
                };
                if is_live(lock.expires(), self.now) {
                    refusals.push(held(prefix, lock, Some(under)));
                } else {
                    evict(&mut evicted, other);
                }
            }
        }
        Ok(evicted)
    }

    /// Move the directory generation entries, the job's own entries and the
    /// evicted jobs' entries to the new record `new`.
    fn take(
        &mut self,
        job: &str,
        wanted: &[String],
        old: Option<&LockRecord>,
        new: &str,
        evicted: &[&str],
    ) -> Result<(), PlanError> {
        let write = || After::Write(new.to_owned());

        // The directory generation entries: one per prefix above each wanted
        // path and per wanted prefix, moved from the value this snapshot saw
        // to the new record; in a batch, only by the first claim to touch it.
        for path in wanted {
            let keys = ancestors(path).chain(path.ends_with('/').then_some(path.as_str()));
            for key in keys {
                let entry = self.dir_entry(key);
                if self.changes(&entry) {
                    continue;
                }
                self.plan.set(&entry, self.view.oid(&entry), write())?;
            }
        }

        // The job's own entry, and the paths it held before but no longer lists.
        let jobs = job_entry(job);
        if let Some(old) = old {
            let before = old.raw().oid();
            self.plan.set(&jobs, Some(before), write())?;
            for path in old.paths() {
                if wanted.contains(path) {
                    continue;
                }
                let entry = self.path_entry(path);
                if self.view.oid(&entry) == Some(before) {
                    self.plan.set(&entry, Some(before), After::Delete)?;
                }
            }
        } else {
            self.plan.set(&jobs, None, write())?;
        }

        // An expired lock in the way ends whole, descendants included; the
        // wanted paths it held pass to the new record.
        for other in evicted {
            self.terminate(other)?;
        }
        for path in wanted {
            let entry = self.path_entry(path);
            if let Some(current) = self.view.lock(&entry)
                && evicted.contains(&current.job())
            {
                self.plan.redirect(&entry, Some(current.raw().oid()), new)?;
            }
        }
        Ok(())
    }
}
