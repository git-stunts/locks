//! Semaphore planning: pure functions from one decoded [`State`] and a
//! request to a transition [`Plan`] and a [`SemDecision`], and a [`SemView`]
//! of one semaphore. A refusal is a decision, not an error; nothing here
//! prints, exits or runs Git.
//!
//! Follows `sem_read`, `sem_plan_evict_expired`, `sem_plan_generation`,
//! `plan_sem_acquire`, `sem_release_attempt`, `sem_show_line` and the
//! `create` and `delete` verbs of `cmd_sem` (`lib/170-semaphores.sh`), and the
//! semaphore loop of `with_acquire_once` (`lib/160-with.sh`), which admits
//! several semaphores in one plan or none. A live slot of the job is
//! refreshed, as `sem acquire` does; the `active` refusal `with_acquire_once`
//! checks first belongs to the wrapper's caller (git-stunts/locks#14). Liveness
//! and room are decided by the predicates module, and the records a plan
//! writes are checked by the decoder. The caller supplies the clock, the
//! expiry, a fresh acquisition identifier, a fresh generation token and the
//! store's blob hash, so planning is deterministic. The planner names only
//! items of the decode, plan and predicates modules, `std::collections`,
//! `std::fmt` and `std::error::Error`; the allow-list test in `tests/claim.rs`
//! enforces it.
//!
//! A semaphore's metadata, generation and slots are read only from the exact
//! entries `sem/<name>/meta`, `sem/<name>/gen` and `sem/<name>/slots/<job>`.
//! Slots are visited in the state's entry order, which is the order of
//! `refs_under` in the Bash reference.
//!
//! Every plan against an existing semaphore except a delete writes a new
//! generation entry and verifies the metadata, as `sem_plan_generation` does:
//! any concurrent change to the semaphore's membership changes the root the
//! plan was made against, and the plan's root comparison fails.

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

use crate::decode::{meta_record, slot_record, valid_job};
use crate::{
    After, Plan, PlanConflict, Record, RecordProblem, SEMAPHORE_SCHEMA, SLOT_COUNT_MAX,
    SLOT_SCHEMA, SemaphoreMeta, SlotRecord, State, WEIGHTED_SLOT_SCHEMA, has_room, is_live,
    live_slot_count,
};

/// A `sem create` request, already parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemCreate {
    /// The semaphore name.
    pub semaphore: String,
    /// The capacity, from 1 through `INTEGER_MAX`.
    pub capacity: u64,
    /// A fresh generation token; the generation entry holds
    /// `generation <token>`.
    pub generation: String,
}

/// One semaphore of an acquisition, with its slot count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemClaim {
    /// The semaphore name.
    pub semaphore: String,
    /// The slots to hold, from 1 through [`SLOT_COUNT_MAX`]. `None` holds
    /// one slot, or as many as the job's live slot record holds, so that a
    /// refresh keeps its count.
    pub count: Option<u64>,
}

/// A `sem acquire`, or the semaphores of a `with` admission, already parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemAcquire {
    /// The job ID.
    pub job: String,
    /// The holder, one UTF-8 line.
    pub holder: String,
    /// The expiry the caller computed from the clock and the TTL.
    pub expires: u64,
    /// A fresh acquisition identifier, used for each semaphore where the job
    /// holds no live slot. A live slot of the job keeps its acquisition.
    pub acquisition: String,
    /// The semaphores, each named once, admitted all together or not at all.
    pub semaphores: Vec<SemClaim>,
    /// A fresh generation token for every semaphore of the plan.
    pub generation: String,
}

/// A `sem release`, already parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemRelease {
    /// The semaphore name.
    pub semaphore: String,
    /// The job ID.
    pub job: String,
    /// The `--record` guard: the object ID the job's slot must name.
    pub record: Option<String>,
    /// The `--acquisition` guard: the acquisition the job's slot must hold.
    pub acquisition: Option<String>,
    /// A fresh generation token.
    pub generation: String,
}

/// One reason a semaphore command is refused; each is one Bash line of
/// `sem_missing` or `sem_refusal` (`lib/170-semaphores.sh`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemRefusal {
    /// The semaphore has no metadata: the `missing` event.
    Missing {
        /// The semaphore.
        semaphore: String,
    },
    /// `create` names a semaphore that has metadata.
    Exists {
        /// The semaphore.
        semaphore: String,
    },
    /// The requested slots do not fit beside the other jobs' live slots.
    Capacity {
        /// The semaphore.
        semaphore: String,
        /// Its capacity.
        capacity: u64,
        /// Its live slots, the job's own included.
        live: u64,
    },
    /// `delete` names a semaphore with live slots.
    Live {
        /// The semaphore.
        semaphore: String,
        /// Its live slots.
        live: u64,
    },
}

/// One admitted semaphore: the fields of the Bash `acquired` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotGrant {
    /// The semaphore.
    pub semaphore: String,
    /// The job ID.
    pub job: String,
    /// The holder.
    pub holder: String,
    /// The claim time: the planning clock.
    pub claimed: u64,
    /// The expiry.
    pub expires: u64,
    /// The live slots once the plan is published.
    pub live: u64,
    /// The capacity.
    pub capacity: u64,
    /// The object ID of the new slot record.
    pub record: String,
    /// The acquisition identifier.
    pub acquisition: String,
    /// The slots the record holds.
    pub count: u64,
}

/// The decision about one semaphore command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemDecision {
    /// The semaphore would be created.
    Created {
        /// The semaphore.
        semaphore: String,
        /// Its capacity.
        capacity: u64,
    },
    /// Every requested semaphore would be acquired, in request order.
    Acquired(Vec<SlotGrant>),
    /// The job's slot would be released.
    Released {
        /// The semaphore.
        semaphore: String,
        /// The job.
        job: String,
        /// The live slots once the plan is published.
        live: u64,
        /// The capacity.
        capacity: u64,
    },
    /// Nothing to release: the job has no slot, or (`superseded`) a guard
    /// does not match its slot.
    Nothing {
        /// The semaphore.
        semaphore: String,
        /// The job.
        job: String,
        /// Whether a guard did not match.
        superseded: bool,
    },
    /// The semaphore and its slots would be deleted.
    Deleted {
        /// The semaphore.
        semaphore: String,
    },
    /// The command is refused; for several semaphores, on the first that
    /// refuses, in request order.
    Refused(SemRefusal),
}

/// A planned semaphore command: the plan, the decision, and the record blobs
/// the plan writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemPlanned {
    /// The transitions to publish; empty for a refusal or `nothing`.
    pub plan: Plan,
    /// The decision.
    pub decision: SemDecision,
    /// The bytes of every blob a planned write names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

/// Why planning stopped without a decision. Each is an error of the whole
/// command, not a refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemPlanError {
    /// An acquisition does not name a semaphore.
    EmptyAcquisition,
    /// A semaphore name does not match the identifier grammar.
    InvalidName(String),
    /// Two statements about one entry contradict each other.
    Conflict(PlanConflict),
    /// An acquisition names one semaphore twice.
    Duplicate(String),
    /// A requested slot count is outside 1 through [`SLOT_COUNT_MAX`].
    Count {
        /// The semaphore.
        semaphore: String,
        /// The count.
        count: u64,
    },
    /// The generation token would leave the semaphore's generation entry
    /// unchanged.
    Generation(String),
    /// A semaphore's live slots add up past `INTEGER_MAX`; a root that passed
    /// [`crate::validate_relations`] has none.
    Overflow(String),
    /// A record the plan writes breaks a record rule.
    Record {
        /// The semaphore.
        semaphore: String,
        /// What is wrong.
        problem: RecordProblem,
    },
}

impl From<PlanConflict> for SemPlanError {
    fn from(conflict: PlanConflict) -> Self {
        Self::Conflict(conflict)
    }
}

impl fmt::Display for SemPlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyAcquisition => f.write_str("sem acquire needs a <name>"),
            Self::InvalidName(semaphore) => write!(
                f,
                "semaphore name '{semaphore}' must match [A-Za-z0-9][A-Za-z0-9._-]*"
            ),
            Self::Conflict(conflict) => write!(f, "{conflict}"),
            Self::Duplicate(semaphore) => write!(f, "duplicate semaphore name '{semaphore}'"),
            Self::Count { semaphore, count } => write!(
                f,
                "semaphore {semaphore}: slot count {count} is not from 1 through {SLOT_COUNT_MAX}"
            ),
            Self::Generation(semaphore) => {
                write!(
                    f,
                    "semaphore {semaphore}: the generation token is not fresh"
                )
            }
            Self::Overflow(semaphore) => {
                write!(f, "semaphore {semaphore}: live slot count overflows")
            }
            Self::Record { semaphore, problem } => {
                write!(f, "semaphore {semaphore}: new record: {problem}")
            }
        }
    }
}

impl std::error::Error for SemPlanError {}

fn validate_name(name: &str) -> Result<(), SemPlanError> {
    if valid_job(name) {
        Ok(())
    } else {
        Err(SemPlanError::InvalidName(name.to_owned()))
    }
}

/// One live slot, as `sem show` lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotView {
    /// The job ID.
    pub job: String,
    /// The holder.
    pub holder: String,
    /// The claim time.
    pub claimed: u64,
    /// The expiry.
    pub expires: u64,
    /// The object ID of the slot record.
    pub record: String,
    /// The acquisition identifier.
    pub acquisition: String,
    /// The slots the record holds.
    pub count: u64,
}

/// One semaphore as a snapshot shows it: the fields of `sem_show_line`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemView {
    /// The semaphore.
    pub semaphore: String,
    /// Its canonical capacity.
    pub capacity: u64,
    /// Its live slots, each weighted by its count.
    pub live: u64,
    /// The object ID of its generation entry, if any.
    pub generation: Option<String>,
    /// Its live slots, in entry order.
    pub slots: Vec<SlotView>,
}

/// The entries of one semaphore in a state.
struct Semaphore<'s> {
    name: &'s str,
    meta: Option<&'s SemaphoreMeta>,
    generation: Option<&'s str>,
    slots: Vec<&'s SlotRecord>,
}

impl<'s> Semaphore<'s> {
    fn read(state: &'s State, name: &'s str) -> Self {
        let mut semaphore = Self {
            name,
            meta: None,
            generation: None,
            slots: Vec::new(),
        };
        let meta = meta_entry(name);
        let generation = gen_entry(name);
        let slots = format!("sem/{name}/slots/").into_bytes();
        for entry in &state.entries {
            match &entry.record {
                Record::SemaphoreMeta(metadata) if entry.name == meta => {
                    semaphore.meta = Some(metadata);
                }
                Record::Opaque(raw) if entry.name == generation => {
                    semaphore.generation = Some(raw.oid());
                }
                Record::Slot(slot) if entry.name.starts_with(&slots) => {
                    semaphore.slots.push(slot);
                }
                _ => {}
            }
        }
        semaphore
    }

    fn missing(&self) -> SemRefusal {
        SemRefusal::Missing {
            semaphore: self.name.to_owned(),
        }
    }

    /// The live slots at `now`, weighted.
    fn live(&self, now: u64) -> Result<u64, SemPlanError> {
        live_slot_count(self.slots.iter().copied(), now)
            .ok_or_else(|| SemPlanError::Overflow(self.name.to_owned()))
    }

    /// The job's slot record, live or not.
    fn own(&self, job: &str) -> Option<&'s SlotRecord> {
        self.slots.iter().copied().find(|slot| slot.job() == job)
    }

    /// `sem_plan_evict_expired`: delete every expired slot except `keep`'s.
    fn evict_expired(&self, plan: &mut Plan, keep: &str, now: u64) -> Result<(), SemPlanError> {
        for slot in &self.slots {
            if is_live(slot.expires(), now) || slot.job() == keep {
                continue;
            }
            plan.set(
                &slot_entry(self.name, slot.job()),
                Some(slot.raw().oid()),
                After::Delete,
            )?;
        }
        Ok(())
    }

    /// `sem_plan_generation`: move the generation entry to `generation` and
    /// verify the metadata.
    fn generation(
        &self,
        plan: &mut Plan,
        meta: &SemaphoreMeta,
        generation: &str,
    ) -> Result<(), SemPlanError> {
        if self.generation == Some(generation) {
            return Err(SemPlanError::Generation(self.name.to_owned()));
        }
        plan.set(
            &gen_entry(self.name),
            self.generation,
            After::Write(generation.to_owned()),
        )?;
        plan.set(
            &meta_entry(self.name),
            Some(meta.raw().oid()),
            After::Verify,
        )?;
        Ok(())
    }
}

fn meta_entry(name: &str) -> Vec<u8> {
    format!("sem/{name}/meta").into_bytes()
}

fn gen_entry(name: &str) -> Vec<u8> {
    format!("sem/{name}/gen").into_bytes()
}

fn slot_entry(name: &str, job: &str) -> Vec<u8> {
    format!("sem/{name}/slots/{job}").into_bytes()
}

/// Fields of the slot record written by acquisition and renewal.
struct NewSlot<'a> {
    semaphore: &'a str,
    job: &'a str,
    holder: &'a str,
    claimed: u64,
    expires: u64,
    acquisition: &'a str,
    count: Option<u64>,
}

impl NewSlot<'_> {
    fn blob(&self, hash: &dyn Fn(&[u8]) -> String) -> Result<(String, Vec<u8>), SemPlanError> {
        let (schema, count_line) = match self.count {
            Some(count) => (WEIGHTED_SLOT_SCHEMA, format!("\ncount: {count}")),
            None => (SLOT_SCHEMA, String::new()),
        };
        let bytes = format!(
            "schema: {schema}\nsemaphore: {}\njob: {}\nholder: {}\nclaimed: {}\nexpires: {}\nacquisition: {}{count_line}\n",
            self.semaphore, self.job, self.holder, self.claimed, self.expires, self.acquisition
        )
        .into_bytes();
        let record = hash(&bytes);
        slot_record(record.clone(), bytes.clone()).map_err(|problem| SemPlanError::Record {
            semaphore: self.semaphore.to_owned(),
            problem,
        })?;
        Ok((record, bytes))
    }
}

/// The planning state of one command: the plan and the blobs it writes.
struct Planning<'h> {
    hash: &'h dyn Fn(&[u8]) -> String,
    plan: Plan,
    blobs: BTreeMap<String, Vec<u8>>,
}

impl<'h> Planning<'h> {
    fn new(state: &State, hash: &'h dyn Fn(&[u8]) -> String) -> Self {
        Self {
            hash,
            plan: Plan::new(state.root.clone()),
            blobs: BTreeMap::new(),
        }
    }

    /// Write `text` and the newline `write_blob` adds as a planned blob, and
    /// return its object ID and bytes.
    fn blob(&mut self, text: &str) -> (String, Vec<u8>) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\n');
        let oid = (self.hash)(&bytes);
        self.blobs.insert(oid.clone(), bytes.clone());
        (oid, bytes)
    }

    /// The generation blob for `token`.
    fn generation(&mut self, token: &str) -> String {
        self.blob(&format!("generation {token}")).0
    }

    fn decided(self, decision: SemDecision) -> SemPlanned {
        SemPlanned {
            plan: self.plan,
            decision,
            blobs: self.blobs,
        }
    }

    /// A decision that publishes nothing.
    fn nothing(self, decision: SemDecision) -> SemPlanned {
        SemPlanned {
            plan: Plan::new(self.plan.observed_root().map(str::to_owned)),
            decision,
            blobs: BTreeMap::new(),
        }
    }
}

/// Plan `sem create` against `state` at `now`. `hash` returns the store's
/// blob object ID for some bytes (`git hash-object --stdin`). `state` is a
/// root that passed [`crate::validate_relations`].
///
/// # Errors
///
/// Returns [`SemPlanError::InvalidName`] when the name is invalid, or
/// [`SemPlanError::Record`] when the metadata would be invalid, as for a
/// zero capacity or one above `INTEGER_MAX`.
pub fn plan_sem_create(
    state: &State,
    request: &SemCreate,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<SemPlanned, SemPlanError> {
    let name = request.semaphore.as_str();
    validate_name(name)?;
    let semaphore = Semaphore::read(state, name);
    let mut planning = Planning::new(state, &hash);
    if semaphore.meta.is_some() {
        return Ok(planning.nothing(SemDecision::Refused(SemRefusal::Exists {
            semaphore: name.to_owned(),
        })));
    }
    let (meta, bytes) = planning.blob(&format!(
        "schema: {SEMAPHORE_SCHEMA}\nsemaphore: {name}\ncapacity: {}\ncreated: {now}",
        request.capacity
    ));
    let checked = meta_record(meta.clone(), bytes).map_err(|problem| SemPlanError::Record {
        semaphore: name.to_owned(),
        problem,
    })?;
    let generation = planning.generation(&request.generation);
    planning
        .plan
        .set(&meta_entry(name), None, After::Write(meta))?;
    planning.plan.set(
        &gen_entry(name),
        semaphore.generation,
        After::Write(generation),
    )?;
    Ok(planning.decided(SemDecision::Created {
        semaphore: name.to_owned(),
        capacity: checked.capacity(),
    }))
}

/// Plan the acquisition of every requested semaphore against `state` at
/// `now`, in request order, all or none: the plan is empty unless every
/// semaphore admits the job. For each, the expired slots of other jobs are
/// evicted, the job's own slot (live or expired) moves to the new record, and
/// the generation entry moves. A live slot of the job is refreshed: it keeps
/// its acquisition, and its count unless the request names one. `hash` is as
/// for [`plan_sem_create`].
///
/// # Errors
///
/// Returns a [`SemPlanError`] when the request names no semaphores, an
/// invalid name, or a duplicate name, or when a count is out of range, the
/// generation token is not fresh, a slot record would be invalid, or the
/// root's live slots overflow.
pub fn plan_sem_acquire(
    state: &State,
    request: &SemAcquire,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<SemPlanned, SemPlanError> {
    if request.semaphores.is_empty() {
        return Err(SemPlanError::EmptyAcquisition);
    }
    let mut seen = BTreeSet::new();
    for claim in &request.semaphores {
        validate_name(&claim.semaphore)?;
        if !seen.insert(claim.semaphore.as_str()) {
            return Err(SemPlanError::Duplicate(claim.semaphore.clone()));
        }
    }
    let mut planning = Planning::new(state, &hash);
    let generation = planning.generation(&request.generation);
    let mut grants = Vec::with_capacity(request.semaphores.len());
    for claim in &request.semaphores {
        match acquire_one(state, request, claim, &generation, now, &mut planning)? {
            Ok(grant) => grants.push(grant),
            Err(refusal) => return Ok(planning.nothing(SemDecision::Refused(refusal))),
        }
    }
    Ok(planning.decided(SemDecision::Acquired(grants)))
}

/// `plan_sem_acquire` for one semaphore of the request.
fn acquire_one(
    state: &State,
    request: &SemAcquire,
    claim: &SemClaim,
    generation: &str,
    now: u64,
    planning: &mut Planning<'_>,
) -> Result<Result<SlotGrant, SemRefusal>, SemPlanError> {
    let name = claim.semaphore.as_str();
    let job = request.job.as_str();
    let semaphore = Semaphore::read(state, name);
    let Some(meta) = semaphore.meta else {
        return Ok(Err(semaphore.missing()));
    };
    let capacity = meta.capacity();
    let live = semaphore.live(now)?;
    let own = semaphore.own(job);
    let own_live = own
        .filter(|slot| is_live(slot.expires(), now))
        .map_or(0, SlotRecord::weight);
    let count = claim
        .count
        .unwrap_or(if own_live == 0 { 1 } else { own_live });
    if count == 0 || count > SLOT_COUNT_MAX {
        return Err(SemPlanError::Count {
            semaphore: name.to_owned(),
            count,
        });
    }
    let others = live
        .checked_sub(own_live)
        .ok_or_else(|| SemPlanError::Overflow(name.to_owned()))?;
    if !has_room(others, count, capacity) {
        return Ok(Err(SemRefusal::Capacity {
            semaphore: name.to_owned(),
            capacity,
            live,
        }));
    }
    // A refresh keeps the acquisition; a re-acquisition after expiry mints one.
    let acquisition = match own {
        Some(slot) if own_live > 0 => slot.acquisition().as_str(),
        _ => request.acquisition.as_str(),
    };
    let (record, bytes) = NewSlot {
        semaphore: name,
        job,
        holder: &request.holder,
        claimed: now,
        expires: request.expires,
        acquisition,
        count: (count > 1).then_some(count),
    }
    .blob(planning.hash)?;
    planning.blobs.insert(record.clone(), bytes);
    semaphore.evict_expired(&mut planning.plan, job, now)?;
    planning.plan.set(
        &slot_entry(name, job),
        own.map(|slot| slot.raw().oid()),
        After::Write(record.clone()),
    )?;
    semaphore.generation(&mut planning.plan, meta, generation)?;
    Ok(Ok(SlotGrant {
        semaphore: name.to_owned(),
        job: job.to_owned(),
        holder: request.holder.clone(),
        claimed: now,
        expires: request.expires,
        // `has_room` bounds the sum by the capacity.
        live: others.saturating_add(count),
        capacity,
        record,
        acquisition: acquisition.to_owned(),
        count,
    }))
}

/// Plan the rewrite of `slot` with expiry `expires` and every other field
/// kept (its schema and count, holder, `claimed` value and acquisition), for
/// the supervised renewal of `with --renew`. The membership of the semaphore
/// does not change, so neither its generation entry nor any other slot does.
/// Returns the new record's object ID and bytes.
pub(crate) fn rewrite_slot_expiry(
    plan: &mut Plan,
    slot: &SlotRecord,
    expires: u64,
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<(String, Vec<u8>), SemPlanError> {
    let name = slot.semaphore();
    let job = slot.job();
    let (record, bytes) = NewSlot {
        semaphore: name,
        job,
        holder: slot.holder(),
        claimed: slot.claimed(),
        expires,
        acquisition: slot.acquisition().as_str(),
        count: slot.count(),
    }
    .blob(hash)?;
    plan.set(
        &slot_entry(name, job),
        Some(slot.raw().oid()),
        After::Write(record.clone()),
    )?;
    Ok((record, bytes))
}

/// Plan `sem release` against `state` at `now`: the job's slot, live or
/// expired, is deleted when each given guard matches its own field (the
/// record guard the slot's object ID, the acquisition guard its acquisition),
/// with the other jobs' expired slots and a generation move. `hash` is as for
/// [`plan_sem_create`].
///
/// # Errors
///
/// Returns a [`SemPlanError`] when the name is invalid, the generation token
/// is not fresh, or the root's live slots overflow.
pub fn plan_sem_release(
    state: &State,
    request: &SemRelease,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<SemPlanned, SemPlanError> {
    plan_sem_release_with(state, request, now, hash, ExpiredSlots::Evict)
}

/// Plan the wrapper's guarded release of its own slot, as Bash `with_cleanup` does.
pub(crate) fn plan_sem_cleanup(
    state: &State,
    request: &SemRelease,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<SemPlanned, SemPlanError> {
    plan_sem_release_with(state, request, now, hash, ExpiredSlots::Retain)
}

#[derive(Clone, Copy)]
enum ExpiredSlots {
    Evict,
    Retain,
}

fn plan_sem_release_with(
    state: &State,
    request: &SemRelease,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
    expired: ExpiredSlots,
) -> Result<SemPlanned, SemPlanError> {
    let name = request.semaphore.as_str();
    validate_name(name)?;
    let job = request.job.as_str();
    let semaphore = Semaphore::read(state, name);
    let mut planning = Planning::new(state, &hash);
    let Some(meta) = semaphore.meta else {
        return Ok(planning.nothing(SemDecision::Refused(semaphore.missing())));
    };
    let nothing = |superseded| SemDecision::Nothing {
        semaphore: name.to_owned(),
        job: job.to_owned(),
        superseded,
    };
    let Some(own) = semaphore.own(job) else {
        return Ok(planning.nothing(nothing(false)));
    };
    let record_differs = request
        .record
        .as_deref()
        .is_some_and(|record| record != own.raw().oid());
    let acquisition_differs = request
        .acquisition
        .as_deref()
        .is_some_and(|acquisition| acquisition != own.acquisition().as_str());
    if record_differs || acquisition_differs {
        return Ok(planning.nothing(nothing(true)));
    }
    let live = semaphore.live(now)?;
    let own_live = if is_live(own.expires(), now) {
        own.weight()
    } else {
        0
    };
    let after = live
        .checked_sub(own_live)
        .ok_or_else(|| SemPlanError::Overflow(name.to_owned()))?;
    let generation = planning.generation(&request.generation);
    if matches!(expired, ExpiredSlots::Evict) {
        semaphore.evict_expired(&mut planning.plan, job, now)?;
    }
    planning
        .plan
        .set(&slot_entry(name, job), Some(own.raw().oid()), After::Delete)?;
    semaphore.generation(&mut planning.plan, meta, &generation)?;
    Ok(planning.decided(SemDecision::Released {
        semaphore: name.to_owned(),
        job: job.to_owned(),
        live: after,
        capacity: meta.capacity(),
    }))
}

/// Plan `sem delete` against `state` at `now`: refused while any slot is
/// live; otherwise the metadata, the generation and every slot are deleted.
///
/// # Errors
///
/// Returns a [`SemPlanError`] when the name is invalid or the root's live
/// slots overflow.
pub fn plan_sem_delete(
    state: &State,
    semaphore: &str,
    now: u64,
) -> Result<SemPlanned, SemPlanError> {
    let name = semaphore;
    validate_name(name)?;
    let semaphore = Semaphore::read(state, name);
    let mut plan = Plan::new(state.root.clone());
    let decided = |plan, decision| SemPlanned {
        plan,
        decision,
        blobs: BTreeMap::new(),
    };
    let Some(meta) = semaphore.meta else {
        return Ok(decided(plan, SemDecision::Refused(semaphore.missing())));
    };
    let live = semaphore.live(now)?;
    if live > 0 {
        let refusal = SemRefusal::Live {
            semaphore: name.to_owned(),
            live,
        };
        return Ok(decided(plan, SemDecision::Refused(refusal)));
    }
    plan.set(&meta_entry(name), Some(meta.raw().oid()), After::Delete)?;
    if let Some(generation) = semaphore.generation {
        plan.set(&gen_entry(name), Some(generation), After::Delete)?;
    }
    for slot in &semaphore.slots {
        plan.set(
            &slot_entry(name, slot.job()),
            Some(slot.raw().oid()),
            After::Delete,
        )?;
    }
    let deleted = SemDecision::Deleted {
        semaphore: name.to_owned(),
    };
    Ok(decided(plan, deleted))
}

/// The semaphore `name` as `state` shows it at `now`, or `None` when it has
/// no metadata (the `missing` event).
///
/// # Errors
///
/// Returns [`SemPlanError::InvalidName`] when the name is invalid or
/// [`SemPlanError::Overflow`] when its live slots overflow.
pub fn view_sem(state: &State, name: &str, now: u64) -> Result<Option<SemView>, SemPlanError> {
    validate_name(name)?;
    let semaphore = Semaphore::read(state, name);
    let Some(meta) = semaphore.meta else {
        return Ok(None);
    };
    Ok(Some(SemView {
        semaphore: name.to_owned(),
        capacity: meta.capacity(),
        live: semaphore.live(now)?,
        generation: semaphore.generation.map(str::to_owned),
        slots: semaphore
            .slots
            .iter()
            .filter(|slot| is_live(slot.expires(), now))
            .map(|slot| SlotView {
                job: slot.job().to_owned(),
                holder: slot.holder().to_owned(),
                claimed: slot.claimed(),
                expires: slot.expires(),
                record: slot.raw().oid().to_owned(),
                acquisition: slot.acquisition().as_str().to_owned(),
                count: slot.weight(),
            })
            .collect(),
    }))
}
