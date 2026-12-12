//! Renewal, release and sweep planning: pure functions from one decoded
//! [`State`] to a transition [`Plan`] and decisions. A refusal or an absent
//! job is a decision, not an error; nothing here prints, exits or runs Git.
//!
//! Follows `cmd_extend` (`lib/140-extend.sh`), `cmd_release`
//! (`lib/110-release.sh`) and `cmd_sweep` (`lib/150-sweep.sh`), with
//! `descendants`, `plan_delete_job`, `plan_terminate` and `record_text`
//! (`lib/080-families.sh`), shared with the claim planner. Liveness and the
//! renewed expiry are decided by the predicates module. The caller supplies
//! the clock and the store's blob hash, so planning is deterministic. The
//! planner names only items of the decode, plan and predicates modules, the
//! claim planner's record and family helpers, `std::collections` and
//! `std::fmt`; the allow-list test in `tests/claim.rs` enforces it.
//!
//! Renewal and release plan against the snapshot each attempt reads. Sweep
//! captures one [`SweepListing`] at the initial clock. Its publications plan
//! against the latest snapshot, but [`plan_sweep`] only removes a listed job
//! if its original record still matches. A successful publication suppresses
//! later reports for the jobs it already removed as descendants.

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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use crate::claim::{NewRecord, View, delete_job, descendants, job_entry, path_entry, record_text};
use crate::decode::lock_record;
use crate::semaphore::{SemPlanError, rewrite_slot_expiry};
use crate::{
    After, LockRecord, Plan, PlanConflict, Record, RecordProblem, State, is_live, lease_expiry,
    lease_room,
};

/// An `extend`, already parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtendRequest {
    /// The job ID.
    pub job: String,
    /// A positive TTL in seconds. The command parser rejects zero before
    /// planning; direct callers must supply a positive value. The planner
    /// checks that the planning clock plus this TTL fits `INTEGER_MAX`.
    pub ttl: u64,
    /// The `--acquisition` guard: the acquisition the job's record must hold.
    pub acquisition: Option<String>,
}

/// Why a renewal is refused: the `reason` of the Bash `renewal_refusal` line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenewalRefusal {
    /// The acquisition guard does not match the job's record.
    Superseded,
    /// The job's record is not live at the planning clock.
    Expired,
}

impl RenewalRefusal {
    /// The refusal's `reason` text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Superseded => "superseded",
            Self::Expired => "expired",
        }
    }
}

/// The decision about one renewal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtendDecision {
    /// The job's record would be rewritten: the fields of the Bash `extended`
    /// line, with the new record and the acquisition it keeps.
    Extended {
        /// The job.
        job: String,
        /// The new expiry.
        expires: u64,
        /// The object ID of the new record.
        record: String,
        /// The acquisition identifier, unchanged.
        acquisition: String,
    },
    /// The job has no record: the `missing` event.
    Missing {
        /// The job.
        job: String,
    },
    /// The renewal is refused.
    Refused {
        /// The job.
        job: String,
        /// Why.
        reason: RenewalRefusal,
    },
}

/// A planned renewal: the plan, the decision, and the record blob the plan
/// writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtendPlanned {
    /// The transitions to publish; empty unless the job is extended.
    pub plan: Plan,
    /// The decision.
    pub decision: ExtendDecision,
    /// Names of renewed semaphores in acknowledgement order.
    pub semaphores: Vec<String>,
    /// The bytes of every blob a planned write names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

/// One `--job` of a `release`, already parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseRequest {
    /// The job ID.
    pub job: String,
    /// The `--record` guard: the object ID the job's record must have.
    pub record: Option<String>,
    /// The `--acquisition` guard: the acquisition the job's record must hold.
    pub acquisition: Option<String>,
}

/// The decision about one released job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseDecision {
    /// The job and its descendants would be deleted: the Bash `released`
    /// line.
    Released {
        /// The job.
        job: String,
        /// The path entries deleted for the job and its descendants.
        paths: usize,
        /// The descendants, in byte order.
        cascaded: Vec<String>,
    },
    /// Nothing to release: the job has no record, or (`superseded`) a guard
    /// does not match it.
    Nothing {
        /// The job.
        job: String,
        /// Whether a guard did not match.
        superseded: bool,
    },
}

/// A planned release: the plan and the decisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleasePlanned {
    /// The transitions to publish; empty when nothing is released.
    pub plan: Plan,
    /// The decisions in the order the Bash reference prints them: each
    /// released job in request order, then each superseded job, then each
    /// absent job. A job requested again after it was released gets no
    /// second `Released`; a job requested after an earlier request cascaded
    /// it gets its own, with its paths counted again, as Bash's `present`
    /// list does.
    pub decisions: Vec<ReleaseDecision>,
}

/// One swept job: the fields of the Bash `swept` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Swept {
    /// The expired job.
    pub job: String,
    /// Its holder.
    pub holder: String,
    /// Its expiry.
    pub expires: u64,
    /// Its descendants not reported by an earlier `Swept`, in byte order.
    pub cascaded: Vec<String>,
}

/// A deletion plan for one candidate and the report it will produce if published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SweepPlanned {
    /// The transitions to publish against the candidate's current snapshot.
    pub plan: Plan,
    /// The report before omitting descendants reported by earlier publications.
    pub swept: Swept,
}

/// One expired job as it appeared in the initial sweep snapshot.
pub struct SweepCandidate {
    job: String,
    record: String,
    holder: String,
    expires: u64,
}

impl SweepCandidate {
    /// The job ID, including when the original record can no longer be swept.
    #[must_use]
    pub fn job(&self) -> &str {
        &self.job
    }
}

/// The fixed sweep candidates and jobs removed by successful publications.
pub struct SweepListing {
    pending: VecDeque<SweepCandidate>,
    published: BTreeSet<String>,
}

impl SweepListing {
    /// List expired jobs from the initial decoded snapshot, in byte order by job ID.
    #[must_use]
    pub fn new(state: &State, now: u64) -> Self {
        let mut candidates: Vec<_> = state
            .entries
            .iter()
            .filter(|entry| entry.name.starts_with(b"jobs/"))
            .filter_map(|entry| match &entry.record {
                Record::Lock(lock) if !is_live(lock.expires(), now) => Some(SweepCandidate {
                    job: lock.job().to_owned(),
                    record: lock.raw().oid().to_owned(),
                    holder: lock.holder().to_owned(),
                    expires: lock.expires(),
                }),
                _ => None,
            })
            .collect();
        candidates.sort_unstable_by(|left, right| left.job.cmp(&right.job));
        Self {
            pending: candidates.into(),
            published: BTreeSet::new(),
        }
    }

    /// Take the next listed job, omitting descendants already swept.
    pub fn next_candidate(&mut self) -> Option<SweepCandidate> {
        while let Some(candidate) = self.pending.pop_front() {
            if !self.published.contains(&candidate.job) {
                return Some(candidate);
            }
        }
        None
    }

    /// Record a successful publication and omit previously reported descendants.
    pub fn record_publication(&mut self, swept: &mut Swept) {
        swept.cascaded.retain(|job| !self.published.contains(job));
        self.published.insert(swept.job.clone());
        self.published.extend(swept.cascaded.iter().cloned());
    }
}

/// Why planning stopped without a decision. Each is an error of the whole
/// command, not a refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleError {
    /// A slot record could not be renewed.
    Slot(SemPlanError),
    /// Two statements about one entry contradict each other.
    Conflict(PlanConflict),
    /// `now + ttl` passes `INTEGER_MAX`: the Bash `expiry_v` usage error.
    Expiry {
        /// The job.
        job: String,
        /// The planning clock.
        now: u64,
        /// The TTL.
        ttl: u64,
    },
    /// The renewed record breaks a record rule.
    Record {
        /// The job.
        job: String,
        /// What is wrong.
        problem: RecordProblem,
    },
}

impl From<PlanConflict> for LifecycleError {
    fn from(conflict: PlanConflict) -> Self {
        Self::Conflict(conflict)
    }
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Slot(error) => write!(f, "{error}"),
            Self::Conflict(conflict) => write!(f, "{conflict}"),
            Self::Expiry { now, .. } => write!(
                f,
                "--ttl exceeds the available expiry range ({} seconds at this clock)",
                lease_room(*now)
            ),
            Self::Record { job, problem } => write!(f, "job {job}: new record: {problem}"),
        }
    }
}

impl std::error::Error for LifecycleError {}

/// Plan `extend` against `state` at `now`, as one attempt of `cmd_extend`:
/// the job must have a record, the acquisition guard (checked first) must
/// match it, and it must be live. The record is rewritten with expiry
/// `now + ttl`, which may shorten the lease, keeping every other field; the
/// job entry and each path entry naming the old record move to the new one.
/// `hash` returns the store's blob object ID for some bytes. `state` is a
/// root that passed [`crate::validate_relations`].
///
/// # Errors
///
/// Returns [`LifecycleError::Expiry`] when `now + ttl` passes `INTEGER_MAX`
/// and the renewal is otherwise admissible, [`LifecycleError::Record`] when
/// the new record is invalid, and [`LifecycleError::Conflict`] when the plan
/// contradicts itself.
pub fn plan_extend(
    state: &State,
    request: &ExtendRequest,
    now: u64,
    hash: impl Fn(&[u8]) -> String,
) -> Result<ExtendPlanned, LifecycleError> {
    let job = request.job.as_str();
    let view = View::new(state);
    let decided = |decision| ExtendPlanned {
        semaphores: Vec::new(),
        plan: Plan::new(state.root.clone()),
        decision,
        blobs: BTreeMap::new(),
    };
    let Some(lock) = view.jobs.get(job).copied() else {
        return Ok(decided(ExtendDecision::Missing {
            job: job.to_owned(),
        }));
    };
    let acquisition = lock.acquisition().as_str();
    let refused = |reason| {
        decided(ExtendDecision::Refused {
            job: job.to_owned(),
            reason,
        })
    };
    if request
        .acquisition
        .as_deref()
        .is_some_and(|guard| guard != acquisition)
    {
        return Ok(refused(RenewalRefusal::Superseded));
    }
    if !is_live(lock.expires(), now) {
        return Ok(refused(RenewalRefusal::Expired));
    }
    let expires = lease_expiry(now, request.ttl).ok_or_else(|| LifecycleError::Expiry {
        job: job.to_owned(),
        now,
        ttl: request.ttl,
    })?;
    let mut plan = Plan::new(state.root.clone());
    let (new, bytes) = rewrite_expiry(&view, &mut plan, lock, expires, &hash)?;
    let mut blobs = BTreeMap::from([(new.clone(), bytes)]);
    let mut semaphores = Vec::new();
    if request.acquisition.is_some() {
        for entry in &state.entries {
            let Record::Slot(slot) = &entry.record else {
                continue;
            };
            if slot.job() != job {
                continue;
            }
            if slot.acquisition().as_str() != acquisition {
                return Ok(refused(RenewalRefusal::Superseded));
            }
            if !is_live(slot.expires(), now) {
                return Ok(refused(RenewalRefusal::Expired));
            }
            let (oid, bytes) = rewrite_slot_expiry(&mut plan, slot, expires, &hash)
                .map_err(LifecycleError::Slot)?;
            blobs.insert(oid, bytes);
            let name = slot.semaphore();
            let generation = format!("sem/{name}/gen").into_bytes();
            let previous = view.oid(&generation);
            // Include the preceding generation so repeated renewals at the same clock still advance.
            let bytes = format!("generation {}\n", previous.unwrap_or("initial")).into_bytes();
            let oid = hash(&bytes);
            plan.set(&generation, previous, After::Write(oid.clone()))?;
            blobs.insert(oid, bytes);
            semaphores.push(name.to_owned());
        }
        semaphores.sort();
    }
    Ok(ExtendPlanned {
        plan,
        decision: ExtendDecision::Extended {
            job: job.to_owned(),
            expires,
            record: new.clone(),
            acquisition: acquisition.to_owned(),
        },
        blobs,
        semaphores,
    })
}

/// Plan the rewrite of `lock`'s record with expiry `expires` and every other
/// field kept, its acquisition and `claimed` value included: the job entry
/// and each path entry naming the old record move to the new one. Returns
/// the new record's object ID and bytes. `extend` and the supervised renewal
/// of `with --renew` share it.
pub(crate) fn rewrite_expiry(
    view: &View<'_>,
    plan: &mut Plan,
    lock: &LockRecord,
    expires: u64,
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<(String, Vec<u8>), LifecycleError> {
    let job = lock.job();
    let bytes = record_text(&NewRecord {
        job,
        holder: lock.holder(),
        claimed: lock.claimed(),
        expires,
        parent: lock.parent(),
        family: lock.family(),
        acquisition: lock.acquisition().as_str(),
        note: lock.note(),
        paths: lock.paths(),
    });
    let new = hash(&bytes);
    lock_record(new.clone(), bytes.clone()).map_err(|problem| LifecycleError::Record {
        job: job.to_owned(),
        problem,
    })?;
    let old = lock.raw().oid();
    plan.set(&job_entry(job), Some(old), After::Write(new.clone()))?;
    for path in lock.paths() {
        let entry = path_entry(hash, path);
        if view.oid(&entry) == Some(old) {
            plan.set(&entry, Some(old), After::Write(new.clone()))?;
        }
    }
    Ok((new, bytes))
}

/// Plan `release` of every requested job against `state`, as one attempt of
/// `cmd_release`. A job with no record is `nothing`; a job whose record
/// differs from a given guard (the record guard its object ID, the
/// acquisition guard its acquisition) is `nothing` with `superseded`;
/// otherwise the job is released, live or expired, with every descendant.
/// `hash` is as for [`plan_extend`].
///
/// # Errors
///
/// Returns [`LifecycleError::Conflict`] when the plan contradicts itself.
pub fn plan_release(
    state: &State,
    requests: &[ReleaseRequest],
    hash: impl Fn(&[u8]) -> String,
) -> Result<ReleasePlanned, LifecycleError> {
    let view = View::new(state);
    let mut plan = Plan::new(state.root.clone());
    let mut released = Vec::new();
    let mut superseded = Vec::new();
    let mut absent = Vec::new();
    let mut present: BTreeSet<&str> = BTreeSet::new();
    for request in requests {
        let job = request.job.as_str();
        let Some(lock) = view.jobs.get(job).copied() else {
            absent.push(job);
            continue;
        };
        let record_differs = request
            .record
            .as_deref()
            .is_some_and(|record| record != lock.raw().oid());
        let acquisition_differs = request
            .acquisition
            .as_deref()
            .is_some_and(|acquisition| acquisition != lock.acquisition().as_str());
        if record_differs || acquisition_differs {
            superseded.push(job);
            continue;
        }
        if !present.insert(job) {
            continue;
        }
        let cascaded = descendants(&view, job);
        let mut paths = delete_job(&view, &mut plan, &hash, job)?;
        for descendant in &cascaded {
            paths = paths.saturating_add(delete_job(&view, &mut plan, &hash, descendant)?);
        }
        released.push(ReleaseDecision::Released {
            job: job.to_owned(),
            paths,
            cascaded: cascaded.into_iter().map(str::to_owned).collect(),
        });
    }
    let nothing = |is_superseded| {
        move |job: &str| ReleaseDecision::Nothing {
            job: job.to_owned(),
            superseded: is_superseded,
        }
    };
    let mut decisions = released;
    decisions.extend(superseded.into_iter().map(nothing(true)));
    decisions.extend(absent.into_iter().map(nothing(false)));
    Ok(ReleasePlanned { plan, decisions })
}

/// Plan deletion of one listed job and its current descendants. Return `None`
/// if the job is absent or its record differs from the initial listing. On a
/// publication race, pass the same candidate and the new snapshot. Expiry is
/// checked when building the listing. `hash` is as for [`plan_extend`].
///
/// # Errors
///
/// Returns [`LifecycleError::Conflict`] when the plan contradicts itself.
pub fn plan_sweep(
    state: &State,
    candidate: &SweepCandidate,
    hash: impl Fn(&[u8]) -> String,
) -> Result<Option<SweepPlanned>, LifecycleError> {
    let request = ReleaseRequest {
        job: candidate.job.clone(),
        record: Some(candidate.record.clone()),
        acquisition: None,
    };
    let planned = plan_release(state, &[request], hash)?;
    let Some(ReleaseDecision::Released { cascaded, .. }) = planned.decisions.into_iter().next()
    else {
        return Ok(None);
    };
    Ok(Some(SweepPlanned {
        plan: planned.plan,
        swept: Swept {
            job: candidate.job.clone(),
            holder: candidate.holder.clone(),
            expires: candidate.expires,
            cascaded,
        },
    }))
}
