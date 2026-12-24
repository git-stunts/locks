//! Admission planning (git-stunts/locks#14): pure functions from one decoded
//! [`State`] to the one plan that admits every requested path and semaphore
//! slot of an acquisition together, to the ownership of an admitted
//! acquisition, to the supervised renewal of every member in one plan
//! (git-stunts/locks#78, [`plan_renewal`]), and to the identity-guarded
//! release of its still-owned members. A refusal or a loss is a decision,
//! not an error; nothing here prints, exits or runs Git.
//!
//! Follows `with_acquire_once`, `with_reason`, `with_verify` and
//! `with_cleanup` (`lib/160-with.sh`), with the weighted, multi-semaphore
//! admission of `docs/decisions/weighted-semaphore-admission.md`
//! (git-stunts/locks#131): the `active` refusals first, then the claim
//! planner's refusals for the paths, then the semaphore planner's for the
//! slots in request order, all against one root. Liveness is decided by the
//! predicates module. The module names only the pure modules, the claim,
//! semaphore and lifecycle planners, `std::collections` and `std::fmt`; the
//! allow-list test in `tests/claim.rs` enforces it.
//!
//! The cleanup plan differs from `with_cleanup` in one way: each still-owned
//! slot is released through the semaphore release planner, which also evicts
//! the other jobs' expired slots of that semaphore, as `sem release` does.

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

use std::collections::BTreeMap;
use std::fmt;

use crate::claim::{ClaimRequest, Decision, Grant, PlanError, Refusal, View, plan_claim};
use crate::lifecycle::{
    LifecycleError, ReleaseDecision, ReleaseRequest, plan_release, rewrite_expiry,
};
use crate::semaphore::{
    SemAcquire, SemClaim, SemDecision, SemPlanError, SemRefusal, SemRelease, SlotGrant,
    plan_sem_acquire, plan_sem_cleanup, rewrite_slot_expiry,
};
use crate::{Plan, PlanConflict, Record, State, is_live, lease_expiry, remaining, renewed_expiry};

/// One acquisition's identity and members: the job, the acquisition ID
/// allocated before admission, whether it holds paths, and the semaphores it
/// holds slots of. Reverification and cleanup are guarded by it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimant {
    /// The job ID.
    pub job: String,
    /// The acquisition ID every member's record must hold.
    pub acquisition: String,
    /// Whether the acquisition holds the job's path record.
    pub paths: bool,
    /// The semaphores it holds a slot of, in request order.
    pub semaphores: Vec<String>,
}

/// One admission request: every member, admitted together or not at all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionRequest {
    /// The job ID.
    pub job: String,
    /// The holder, one UTF-8 line.
    pub holder: String,
    /// The TTL in seconds; each member expires at the planning clock plus it.
    pub ttl: u64,
    /// The parent job of the path record, if any.
    pub parent: Option<String>,
    /// The note of the path record, if any.
    pub note: Option<String>,
    /// The acquisition ID, allocated once before admission.
    pub acquisition: String,
    /// The requested paths; empty for none.
    pub paths: Vec<String>,
    /// The requested semaphores, each with an optional slot count.
    pub semaphores: Vec<SemClaim>,
}

impl AdmissionRequest {
    /// The identity that reverification and cleanup guard by.
    #[must_use]
    pub fn claimant(&self) -> Claimant {
        Claimant {
            job: self.job.clone(),
            acquisition: self.acquisition.clone(),
            paths: !self.paths.is_empty(),
            semaphores: self
                .semaphores
                .iter()
                .map(|claim| claim.semaphore.clone())
                .collect(),
        }
    }
}

/// Why an admission is refused against one root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionRefusal {
    /// The job already holds a live path record (paths requested) or a live
    /// slot of a requested semaphore (`semaphore`): `with_active_refusal`.
    Active {
        /// The semaphore whose live slot the job holds; `None` for the path
        /// record.
        semaphore: Option<String>,
    },
    /// The claim planner refuses the paths, for each reason.
    Paths(Vec<Refusal>),
    /// The semaphore planner refuses the first semaphore that is missing or
    /// lacks room.
    Semaphore(SemRefusal),
}

/// What an admission decides against one root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionDecision {
    /// Every member is admissible: the path record's grant, if paths were
    /// requested, and one grant per semaphore, in request order.
    Admitted {
        /// The path record.
        paths: Option<Grant>,
        /// The slots.
        slots: Vec<SlotGrant>,
    },
    /// Nothing is admitted.
    Refused(AdmissionRefusal),
}

/// A planned admission: one plan for every member, the decision, and the
/// record blobs the plan writes. The plan and blobs are empty unless every
/// member is admitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionPlanned {
    /// The transitions to publish.
    pub plan: Plan,
    /// The decision.
    pub decision: AdmissionDecision,
    /// The bytes of every blob a planned write names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

/// Why admission or cleanup planning stopped without a decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmissionError {
    /// The request names no path and no semaphore.
    Empty,
    /// `now + ttl` passes `INTEGER_MAX`.
    Expiry {
        /// The planning clock.
        now: u64,
        /// The TTL.
        ttl: u64,
    },
    /// The claim planner stopped.
    Paths(PlanError),
    /// The semaphore planner stopped.
    Semaphore(SemPlanError),
    /// The release planner stopped.
    Release(LifecycleError),
    /// The members' plans contradict each other.
    Conflict(PlanConflict),
    /// A planner returned no decision that answers the request.
    Undecided,
}

impl From<PlanConflict> for AdmissionError {
    fn from(conflict: PlanConflict) -> Self {
        Self::Conflict(conflict)
    }
}

impl fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "an admission needs a path or a semaphore"),
            Self::Expiry { now, ttl } => write!(
                f,
                "--ttl {ttl} exceeds the available expiry range at clock {now}"
            ),
            Self::Paths(error) => write!(f, "{error}"),
            Self::Semaphore(error) => write!(f, "{error}"),
            Self::Release(error) => write!(f, "{error}"),
            Self::Conflict(conflict) => write!(f, "{conflict}"),
            Self::Undecided => write!(f, "a planner returned no decision for the admission"),
        }
    }
}

impl std::error::Error for AdmissionError {}

/// The entry of the job's path record.
fn job_entry(job: &str) -> Vec<u8> {
    format!("jobs/{job}").into_bytes()
}

/// The entry of the job's slot of `semaphore`.
fn slot_entry(semaphore: &str, job: &str) -> Vec<u8> {
    format!("sem/{semaphore}/slots/{job}").into_bytes()
}

/// The record `state` names at `entry`, if any.
fn record_at<'s>(state: &'s State, entry: &[u8]) -> Option<&'s Record> {
    state
        .entries
        .iter()
        .find(|candidate| candidate.name == entry)
        .map(|candidate| &candidate.record)
}

/// The expiry and acquisition of the path record or slot at `entry`.
fn member_at<'s>(state: &'s State, entry: &[u8]) -> Option<(u64, &'s str)> {
    match record_at(state, entry)? {
        Record::Lock(lock) => Some((lock.expires(), lock.acquisition().as_str())),
        Record::Slot(slot) => Some((slot.expires(), slot.acquisition().as_str())),
        Record::SemaphoreMeta(_) | Record::Opaque(_) => None,
    }
}

/// Add every transition of `from` to `into`; both were planned against the
/// same root.
fn merge(into: &mut Plan, from: &Plan) -> Result<(), PlanConflict> {
    for (entry, transition) in from.transitions() {
        into.set(
            entry,
            transition.before.as_deref(),
            transition.after.clone(),
        )?;
    }
    Ok(())
}

/// Plan the admission of every member of `request` against `state` at `now`,
/// as one attempt of `with_acquire_once`: an `active` refusal when the job
/// holds a live path record and paths are requested, or a live slot of a
/// requested semaphore; then the paths, then each semaphore, in request
/// order, each refusal ending the attempt with an empty plan. `generation`
/// is the fresh token of every requested semaphore's generation entry.
/// `hash` returns the store's blob object ID for some bytes. `state` is a
/// root that passed [`crate::validate_relations`].
///
/// # Errors
///
/// Returns an [`AdmissionError`] when the request is empty, the expiry is
/// out of range, or a planner stops.
pub fn plan_admission(
    state: &State,
    request: &AdmissionRequest,
    now: u64,
    generation: &str,
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<AdmissionPlanned, AdmissionError> {
    if request.paths.is_empty() && request.semaphores.is_empty() {
        return Err(AdmissionError::Empty);
    }
    let refused = |refusal| AdmissionPlanned {
        plan: Plan::new(state.root.clone()),
        decision: AdmissionDecision::Refused(refusal),
        blobs: BTreeMap::new(),
    };
    let live_at =
        |entry: &[u8]| member_at(state, entry).is_some_and(|(expires, _)| is_live(expires, now));
    if !request.paths.is_empty() && live_at(&job_entry(&request.job)) {
        return Ok(refused(AdmissionRefusal::Active { semaphore: None }));
    }
    for claim in &request.semaphores {
        if live_at(&slot_entry(&claim.semaphore, &request.job)) {
            return Ok(refused(AdmissionRefusal::Active {
                semaphore: Some(claim.semaphore.clone()),
            }));
        }
    }
    let expires = lease_expiry(now, request.ttl).ok_or(AdmissionError::Expiry {
        now,
        ttl: request.ttl,
    })?;
    let mut plan = Plan::new(state.root.clone());
    let mut blobs = BTreeMap::new();
    let mut paths = None;
    if !request.paths.is_empty() {
        let claim = ClaimRequest {
            job: request.job.clone(),
            holder: request.holder.clone(),
            expires,
            parent: request.parent.clone(),
            note: request.note.clone(),
            acquisition: request.acquisition.clone(),
            paths: request.paths.clone(),
        };
        let planned = plan_claim(state, &claim, now, hash).map_err(AdmissionError::Paths)?;
        match planned.decisions.into_iter().next() {
            Some(Decision::Granted(grant)) => paths = Some(grant),
            Some(Decision::Refused(refusals)) => {
                return Ok(refused(AdmissionRefusal::Paths(refusals)));
            }
            None => return Err(AdmissionError::Undecided),
        }
        merge(&mut plan, &planned.plan)?;
        blobs.extend(planned.blobs);
    }
    let mut slots = Vec::new();
    if !request.semaphores.is_empty() {
        let acquire = SemAcquire {
            job: request.job.clone(),
            holder: request.holder.clone(),
            expires,
            acquisition: request.acquisition.clone(),
            semaphores: request.semaphores.clone(),
            generation: generation.to_owned(),
        };
        let planned =
            plan_sem_acquire(state, &acquire, now, hash).map_err(AdmissionError::Semaphore)?;
        match planned.decision {
            SemDecision::Acquired(grants) => slots = grants,
            SemDecision::Refused(refusal) => {
                return Ok(refused(AdmissionRefusal::Semaphore(refusal)));
            }
            SemDecision::Created { .. }
            | SemDecision::Released { .. }
            | SemDecision::Nothing { .. }
            | SemDecision::Deleted { .. } => return Err(AdmissionError::Undecided),
        }
        merge(&mut plan, &planned.plan)?;
        blobs.extend(planned.blobs);
    }
    Ok(AdmissionPlanned {
        plan,
        decision: AdmissionDecision::Admitted { paths, slots },
        blobs,
    })
}

/// Why a member is no longer owned: `with_reason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LossReason {
    /// The member has no record.
    Missing,
    /// The member's record holds another acquisition.
    Superseded,
    /// The member's record is this acquisition's and has expired.
    Expired,
}

impl LossReason {
    /// The `reason` of the Bash `lost` line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Superseded => "superseded",
            Self::Expired => "expired",
        }
    }
}

/// One member that is no longer owned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// The semaphore of a lost slot; `None` for the path record.
    pub semaphore: Option<String>,
    /// Why.
    pub reason: LossReason,
}

/// Every member of `claimant` that `state` does not show it owning live at
/// `now`, the path record first, then each slot in request order, as
/// `with_verify` reports them. Empty when every member is present, holds the
/// acquisition and is live.
#[must_use]
pub fn admission_losses(state: &State, claimant: &Claimant, now: u64) -> Vec<Loss> {
    let reason = |entry: &[u8]| match member_at(state, entry) {
        None => Some(LossReason::Missing),
        Some((_, acquisition)) if acquisition != claimant.acquisition => {
            Some(LossReason::Superseded)
        }
        Some((expires, _)) if !is_live(expires, now) => Some(LossReason::Expired),
        Some(_) => None,
    };
    let mut losses = Vec::new();
    if claimant.paths
        && let Some(reason) = reason(&job_entry(&claimant.job))
    {
        losses.push(Loss {
            semaphore: None,
            reason,
        });
    }
    for semaphore in &claimant.semaphores {
        if let Some(reason) = reason(&slot_entry(semaphore, &claimant.job)) {
            losses.push(Loss {
                semaphore: Some(semaphore.clone()),
                reason,
            });
        }
    }
    losses
}

/// What one supervised renewal cycle (`with --renew`) decides against one
/// root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenewalDecision {
    /// Every member is owned live; the plan moves each expiry that
    /// [`crate::renewed_expiry`] extends, all in one publication.
    Renewed,
    /// Every member is owned live and already expires at or after the cycle's
    /// `now + ttl`: nothing to publish, and the cycle succeeds.
    Unchanged,
    /// These members are not owned live, as [`admission_losses`] reports
    /// them; nothing is published, not even for the other members.
    Lost(Vec<Loss>),
}

/// A planned renewal: the plan, the decision, and the record blobs it writes.
/// The plan and blobs are empty unless the decision is
/// [`RenewalDecision::Renewed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenewalPlanned {
    /// The transitions to publish.
    pub plan: Plan,
    /// The decision.
    pub decision: RenewalDecision,
    /// The bytes of every blob a planned write names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
    /// Whole seconds left on the first existing member to expire, at planning time.
    pub shortest_remaining: Option<u64>,
}

/// Plan one supervised renewal of every member of `claimant` against `state`
/// at `now` for `ttl` seconds, as `docs/decisions/reservation-lifecycle.md`
/// defines it for `with --renew`: when any member is missing, holds another
/// acquisition or has expired, the cycle is a loss and plans nothing.
/// Otherwise each member's new expiry is `max(current, now + ttl)`
/// ([`crate::renewed_expiry`]), so a renewal never shortens a lease; a member
/// already at or past `now + ttl` is left as it is. The rewritten records
/// keep their acquisition, holder, job, `claimed` value and slot count. The
/// path record's job entry and path entries, and every slot, move in the one
/// plan. `hash` is as for [`plan_admission`].
///
/// # Errors
///
/// Returns an [`AdmissionError`] when `now + ttl` is out of range, a
/// rewritten record would be invalid, or the plan contradicts itself.
pub fn plan_renewal(
    state: &State,
    claimant: &Claimant,
    ttl: u64,
    now: u64,
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<RenewalPlanned, AdmissionError> {
    let decided = |decision| RenewalPlanned {
        plan: Plan::new(state.root.clone()),
        decision,
        blobs: BTreeMap::new(),
        shortest_remaining: None,
    };
    let losses = admission_losses(state, claimant, now);
    if !losses.is_empty() {
        return Ok(decided(RenewalDecision::Lost(losses)));
    }
    let fresh = lease_expiry(now, ttl).ok_or(AdmissionError::Expiry { now, ttl })?;
    let mut plan = Plan::new(state.root.clone());
    let mut blobs = BTreeMap::new();
    let mut shortest_remaining = u64::MAX;
    if claimant.paths {
        let Some(Record::Lock(lock)) = record_at(state, &job_entry(&claimant.job)) else {
            return Err(AdmissionError::Undecided);
        };
        let seconds_left = remaining(lock.expires(), now);
        shortest_remaining = shortest_remaining.min(seconds_left);
        if let Some(expires) = renewed_expiry(lock.expires(), fresh) {
            let view = View::new(state);
            let (record, bytes) = rewrite_expiry(&view, &mut plan, lock, expires, hash)
                .map_err(AdmissionError::Release)?;
            blobs.insert(record, bytes);
        }
    }
    for semaphore in &claimant.semaphores {
        let Some(Record::Slot(slot)) = record_at(state, &slot_entry(semaphore, &claimant.job))
        else {
            return Err(AdmissionError::Undecided);
        };
        let seconds_left = remaining(slot.expires(), now);
        shortest_remaining = shortest_remaining.min(seconds_left);
        if let Some(expires) = renewed_expiry(slot.expires(), fresh) {
            let (record, bytes) = rewrite_slot_expiry(&mut plan, slot, expires, hash)
                .map_err(AdmissionError::Semaphore)?;
            blobs.insert(record, bytes);
        }
    }
    if plan.transitions().next().is_none() {
        return Ok(decided(RenewalDecision::Unchanged));
    }
    Ok(RenewalPlanned {
        plan,
        decision: RenewalDecision::Renewed,
        blobs,
        shortest_remaining: Some(shortest_remaining),
    })
}

/// A planned cleanup: one plan releasing every member the acquisition still
/// holds, live or expired, the decisions, the losses, and the blobs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupPlanned {
    /// The transitions to publish; empty when nothing is still held.
    pub plan: Plan,
    /// The path record's release decision, if paths are members.
    pub paths: Option<ReleaseDecision>,
    /// One release decision per semaphore member, in request order.
    pub slots: Vec<SemDecision>,
    /// Every member that was not owned live, as [`admission_losses`] reports.
    pub losses: Vec<Loss>,
    /// The bytes of every blob a planned write names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

/// Plan the release of every member `claimant` still holds in `state` at
/// `now`, guarded by its acquisition, as one attempt of `with_cleanup`: the
/// path record with its descendants, and each slot, whether live or expired.
/// A member that is missing, or whose record holds another acquisition, is
/// left as it is, so a replacement acquisition survives. `generation` gives
/// each released semaphore's generation token, in request order. `hash` is
/// as for [`plan_admission`].
///
/// # Errors
///
/// Returns an [`AdmissionError`] when a planner stops or the members' plans
/// contradict each other.
pub fn plan_cleanup(
    state: &State,
    claimant: &Claimant,
    now: u64,
    generation: &mut dyn FnMut() -> String,
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<CleanupPlanned, AdmissionError> {
    let mut plan = Plan::new(state.root.clone());
    let mut blobs = BTreeMap::new();
    let mut paths = None;
    if claimant.paths {
        let request = ReleaseRequest {
            job: claimant.job.clone(),
            record: None,
            acquisition: Some(claimant.acquisition.clone()),
        };
        let planned = plan_release(state, std::slice::from_ref(&request), hash)
            .map_err(AdmissionError::Release)?;
        merge(&mut plan, &planned.plan)?;
        paths = planned.decisions.into_iter().next();
    }
    let mut slots = Vec::with_capacity(claimant.semaphores.len());
    for semaphore in &claimant.semaphores {
        let request = SemRelease {
            semaphore: semaphore.clone(),
            job: claimant.job.clone(),
            record: None,
            acquisition: Some(claimant.acquisition.clone()),
            generation: generation(),
        };
        let planned =
            plan_sem_cleanup(state, &request, now, hash).map_err(AdmissionError::Semaphore)?;
        merge(&mut plan, &planned.plan)?;
        blobs.extend(planned.blobs);
        slots.push(planned.decision);
    }
    Ok(CleanupPlanned {
        plan,
        paths,
        slots,
        losses: admission_losses(state, claimant, now),
        blobs,
    })
}
