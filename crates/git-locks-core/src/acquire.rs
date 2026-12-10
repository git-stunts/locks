//! The admission API (git-stunts/locks#14): admit every requested path and
//! semaphore slot of one acquisition in one publication under the admission
//! deadline, reverify that the acquisition still owns every member before a
//! caller relies on it, and release its still-owned members guarded by its
//! identity.
//!
//! [`admit`] runs each pass of [`crate::plan_admission`] through the crate's
//! one publication retry loop ([`crate::commit`]) inside the one wait loop,
//! [`crate::acquire_and_wait`], which `sem acquire --wait` also uses.
//! [`reverify`] reads one root and returns an [`Owned`] handle only when every
//! member is present, holds the acquisition and is live; nothing else makes
//! one. [`release`] publishes [`crate::plan_cleanup`] with the same loop and
//! no deadline: at most 200 attempts, as `with_cleanup` makes them. [`renew`]
//! runs one cycle of `with --renew` (git-stunts/locks#78): [`crate::plan_renewal`]
//! through the same loop, within the cycle deadline the caller measures on
//! its monotonic clock.
//!
//! Every Git call of the backend should carry the 10-second budget
//! ([`crate::GitCli::with_budget`], [`crate::GIT_BUDGET`]); the snapshot read
//! and the planner's hashing through the [`crate::Source`] are bounded only
//! when the source is a [`crate::Store::with_read_budget`] store, as the
//! preview uses during admission and renewal. A publication killed at its budget, or whose Git process could
//! not be talked to, may have committed; [`AdmitError::Write`] says so in `uncertain`, and the
//! caller then releases by the request's [`crate::Claimant`] instead of
//! running anything.

use std::time::{Duration, Instant};

use crate::admission::{
    AdmissionDecision, AdmissionError, AdmissionRefusal, AdmissionRequest, Claimant, Loss,
    RenewalDecision, admission_losses, plan_admission, plan_cleanup, plan_renewal,
};
use crate::claim::Grant;
use crate::commit::{CommitError, Committed, Gate, Pass, Planner, Source, commit};
use crate::lifecycle::ReleaseDecision;
use crate::publish::{Backend, Edit, Publication, PublicationWatch, WriteError};
use crate::retry::{Clock, RetryPolicy, SplitMix64};
use crate::semaphore::{SemDecision, SlotGrant};
use crate::wait::{ClockFault, Deadlined, PassEnd, Stopped, WaitClock, Waited, acquire_and_wait};
use crate::{ReadError, State};

/// The lease clock and the fresh tokens a writer draws for each attempt.
pub trait Lease {
    /// The lease clock for one attempt, read afresh for each.
    ///
    /// # Errors
    ///
    /// What is wrong with the clock, reported as a `clock` error.
    fn now(&mut self) -> Result<u64, String>;

    /// Read lease time at the publication gate, separately from planning.
    ///
    /// # Errors
    /// What is wrong with the clock, reported as a `clock` error.
    fn publication_now(&mut self) -> Result<u64, String> {
        self.now()
    }

    /// A fresh token for one semaphore's generation entry at `now`.
    fn generation(&mut self, now: u64) -> String;

    /// Called at each [`Gate`]; does nothing unless the caller pauses there.
    fn gate(&mut self, _gate: Gate) {}
}

/// How an admission ended without an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admitted {
    /// Every member was published in `root`. Reverify before relying on it.
    Published {
        /// The published root.
        root: String,
        /// The path record's grant, if paths were requested.
        paths: Option<Grant>,
        /// One grant per requested semaphore, in request order.
        slots: Vec<SlotGrant>,
    },
    /// The deadline passed with this refusal the last one observed; nothing
    /// of the request is in the root.
    Refused(Refused),
}

/// A refusal of an admission pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A member is held, missing or `active`.
    Admission(AdmissionRefusal),
    /// Every publication attempt of the pass lost its root comparison; Git's
    /// words from the last.
    Transaction(String),
}

/// Why admission, reverification or release stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdmitError {
    /// A root could not be read or breaks an invariant: `store-read`.
    Read(ReadError),
    /// Git refused or did not finish a write: `store-write`. `uncertain`
    /// when a publication was killed or lost after it started, so the root
    /// may hold the request's members.
    Write {
        /// Git's words, or the budget's.
        detail: String,
        /// Whether a publication may have committed.
        uncertain: bool,
    },
    /// The planner refused the request as a whole.
    Plan(AdmissionError),
    /// The lease clock could not be read: `clock`.
    Lease(String),
    /// The waiting clock stopped the wait: `clock`, or a range error.
    Clock(ClockFault),
    /// Every release attempt lost its root comparison; Git's words from the
    /// last. Only [`release`] reports it.
    Transaction(String),
    /// The deadline stopped a replan. Unreachable through [`admit`]: only a
    /// pass after the first can be stopped, and the wait loop then reports
    /// the refusal of the pass before it.
    Stopped,
}

/// An acquisition that a reverification found owning every member live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owned {
    claimant: Claimant,
}

impl Owned {
    /// The identity and members of the owned acquisition.
    #[must_use]
    pub const fn claimant(&self) -> &Claimant {
        &self.claimant
    }
}

/// What a reverification found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reverified {
    /// Every member is present, holds the acquisition and is live.
    Owned(Owned),
    /// These members are not: no handle.
    Lost(Vec<Loss>),
}

/// What a release published and decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Released {
    /// The root the release published; `None` when nothing was still held.
    pub root: Option<String>,
    /// The path record's decision, if paths are members.
    pub paths: Option<ReleaseDecision>,
    /// One decision per semaphore member, in request order.
    pub slots: Vec<SemDecision>,
    /// The members that were not owned live when the release planned.
    pub losses: Vec<Loss>,
}

/// The writer's own failures.
enum Fault {
    Lease(String),
    Plan(AdmissionError),
}

fn fault(fault: Fault) -> AdmitError {
    match fault {
        Fault::Lease(detail) => AdmitError::Lease(detail),
        Fault::Plan(error) => AdmitError::Plan(error),
    }
}

fn stopped(stopped: Stopped<Fault>) -> AdmitError {
    match stopped {
        Stopped::Deadline => AdmitError::Stopped,
        Stopped::Writer(writer) => fault(writer),
    }
}

/// The error of a commit, with `plan` mapping the writer's own.
fn commit_error<E>(
    error: CommitError<E>,
    uncertain: bool,
    plan: impl FnOnce(E) -> AdmitError,
) -> AdmitError {
    match error {
        CommitError::Read(error) => AdmitError::Read(error),
        CommitError::Write(detail) => AdmitError::Write { detail, uncertain },
        CommitError::Plan(error) => plan(error),
        CommitError::Transaction(detail) => AdmitError::Transaction(detail),
    }
}

/// The admission writer: one request, planned at each attempt's clock.
struct Admission<'r, 'l> {
    request: &'r AdmissionRequest,
    lease: &'l mut dyn Lease,
}

impl Planner for Admission<'_, '_> {
    type Value = AdmissionDecision;
    type Error = Fault;

    fn now(&mut self) -> Result<u64, Fault> {
        self.lease.now().map_err(Fault::Lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<AdmissionDecision>, Fault> {
        let generation = self.lease.generation(now);
        let planned =
            plan_admission(state, self.request, now, &generation, hash).map_err(Fault::Plan)?;
        Ok(match planned.decision {
            AdmissionDecision::Admitted { .. } => Pass::Publish {
                plan: planned.plan,
                blobs: planned.blobs,
                value: planned.decision,
            },
            AdmissionDecision::Refused(_) => Pass::Refused(planned.decision),
        })
    }

    fn paths(&self) -> Vec<String> {
        self.request.paths.clone()
    }

    fn gate(&mut self, gate: Gate) {
        self.lease.gate(gate);
    }
}

/// Admit every member of `request` together, waiting up to `wait` seconds of
/// `clock` for a held or missing member, as the module documentation
/// describes. `monotonic` paces replans and measures the backstop.
///
/// # Errors
///
/// Returns an [`AdmitError`] when a pass fails or the waiting clock stops
/// the wait; with `uncertain` set, the caller must release by
/// [`AdmissionRequest::claimant`].
pub fn admit(
    source: &dyn Source,
    backend: &dyn Backend,
    clock: &mut dyn WaitClock,
    monotonic: &dyn Clock,
    lease: &mut dyn Lease,
    request: &AdmissionRequest,
    wait: u64,
) -> Result<Admitted, AdmitError> {
    let watched = PublicationWatch::new(backend);
    let mut writer = Admission { request, lease };
    let waited = acquire_and_wait(wait, clock, monotonic, |deadline| {
        let mut gated = Deadlined::new(&mut writer, deadline);
        let outcome = commit(
            source,
            &watched,
            monotonic,
            RetryPolicy::REPLAN,
            SplitMix64::from_entropy(),
            &mut gated,
        );
        match outcome {
            Ok(Committed::Published {
                root,
                value: AdmissionDecision::Admitted { paths, slots },
            }) => PassEnd::Admitted(Ok(Admitted::Published { root, paths, slots })),
            Ok(
                Committed::Refused(AdmissionDecision::Refused(refusal))
                | Committed::Published {
                    value: AdmissionDecision::Refused(refusal),
                    ..
                },
            ) => PassEnd::Refused(Ok(Admitted::Refused(Refused::Admission(refusal)))),
            Ok(Committed::Refused(AdmissionDecision::Admitted { .. })) => {
                PassEnd::Failed(Err(AdmitError::Plan(AdmissionError::Undecided)))
            }
            Err(CommitError::Transaction(detail)) => {
                PassEnd::Refused(Ok(Admitted::Refused(Refused::Transaction(detail))))
            }
            Err(error) => {
                PassEnd::Failed(Err(commit_error(error, watched.was_uncertain(), stopped)))
            }
        }
    });
    match waited {
        Waited::Admitted(result) | Waited::Refused(result) | Waited::Failed(result) => result,
        Waited::Clock(fault) => Err(AdmitError::Clock(fault)),
    }
}

/// A writer that reads one root and decides without publishing.
struct Inspect<'l, F> {
    lease: &'l mut dyn Lease,
    decide: F,
}

impl<T, F: FnMut(&State, u64) -> T> Planner for Inspect<'_, F> {
    type Value = T;
    type Error = Fault;

    fn now(&mut self) -> Result<u64, Fault> {
        self.lease.now().map_err(Fault::Lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        _hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<T>, Fault> {
        Ok(Pass::Refused((self.decide)(state, now)))
    }

    fn gate(&mut self, gate: Gate) {
        self.lease.gate(gate);
    }
}

/// A backend for writers that never publish.
struct Unused;

impl Backend for Unused {
    fn write_blob(&self, _bytes: &[u8], _deadline: Option<Instant>) -> Result<String, WriteError> {
        Err(WriteError("a read-only pass cannot write".to_owned()))
    }

    fn publish(&self, _: Option<&str>, _: &[Edit], _: Option<Instant>) -> Publication {
        Publication::Failed("a read-only pass cannot publish".to_owned())
    }
}

/// Read one root and check that `claimant` owns every member there, live at
/// the lease clock: `with_verify`.
///
/// # Errors
///
/// Returns [`AdmitError::Read`] when the root cannot be read whole or breaks
/// an invariant, and [`AdmitError::Lease`] when the lease clock fails.
pub fn reverify(
    source: &dyn Source,
    monotonic: &dyn Clock,
    lease: &mut dyn Lease,
    claimant: &Claimant,
) -> Result<Reverified, AdmitError> {
    let mut inspect = Inspect {
        lease,
        decide: |state: &State, now| admission_losses(state, claimant, now),
    };
    let outcome = commit(
        source,
        &Unused,
        monotonic,
        RetryPolicy::REPLAN,
        SplitMix64::from_entropy(),
        &mut inspect,
    );
    match outcome {
        Ok(Committed::Refused(losses) | Committed::Published { value: losses, .. }) => {
            Ok(if losses.is_empty() {
                Reverified::Owned(Owned {
                    claimant: claimant.clone(),
                })
            } else {
                Reverified::Lost(losses)
            })
        }
        Err(error) => Err(commit_error(error, false, fault)),
    }
}

/// How one supervised renewal cycle ended without an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Renewed {
    /// Every member was renewed in `root`, or (`None`) every member already
    /// reached the cycle's `now + ttl` and nothing was published. Either is a
    /// successful cycle.
    Renewed {
        /// The published root; `None` when nothing was published.
        root: Option<String>,
    },
    /// These members are no longer owned live; nothing was published.
    Lost(Vec<Loss>),
    /// The cycle's deadline passed before it published, and the last root it
    /// read showed no loss: an operational failure.
    Late,
}

/// The renewal writer: one cycle's plan, refused once its deadline passes.
struct Renewal<'c, 'l> {
    claimant: &'c Claimant,
    ttl: u64,
    lease: &'l mut dyn Lease,
    monotonic: &'c dyn Clock,
    cycle_deadline: Instant,
    sampled: Instant,
    publication_deadline: Instant,
    observed_lease: Option<(u64, u64)>,
    missed_gate: bool,
}

impl Planner for Renewal<'_, '_> {
    type Value = Renewed;
    type Error = Fault;

    fn now(&mut self) -> Result<u64, Fault> {
        self.sampled = self.monotonic.now();
        self.lease.now().map_err(Fault::Lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Renewed>, Fault> {
        let planned =
            plan_renewal(state, self.claimant, self.ttl, now, hash).map_err(Fault::Plan)?;
        // A loss takes precedence over a passed deadline: the root read last
        // classifies the failure.
        let publish = match planned.decision {
            RenewalDecision::Lost(losses) => return Ok(Pass::Refused(Renewed::Lost(losses))),
            RenewalDecision::Renewed => true,
            RenewalDecision::Unchanged => false,
        };
        if self.missed_gate {
            return Ok(Pass::Refused(Renewed::Late));
        }
        self.publication_deadline = self.cycle_deadline;
        self.observed_lease = planned
            .shortest_remaining
            .map(|seconds_left| (now, seconds_left));
        if let Some(seconds_left) = planned.shortest_remaining {
            // The lease sample has whole-second precision. Reserve up to
            // one second for the fraction of that second already elapsed.
            let budget = Duration::from_secs(seconds_left.saturating_sub(1));
            if let Some(bound) = self.sampled.checked_add(budget) {
                self.publication_deadline = self.cycle_deadline.min(bound);
            }
        }
        if self.monotonic.now() >= self.publication_deadline {
            return Ok(Pass::Refused(Renewed::Late));
        }
        Ok(if publish {
            Pass::Publish {
                plan: planned.plan,
                blobs: planned.blobs,
                value: Renewed::Renewed { root: None },
            }
        } else {
            Pass::Refused(Renewed::Renewed { root: None })
        })
    }

    fn gate(&mut self, gate: Gate) {
        self.lease.gate(gate);
    }

    /// The earlier of the cycle deadline and the bound from the last plan.
    fn deadline(&self) -> Option<Instant> {
        Some(self.publication_deadline)
    }

    fn publication_late(&mut self, deadline_reached: bool) -> Result<bool, Fault> {
        self.missed_gate = deadline_reached;
        if !self.missed_gate
            && let Some((planned_at, seconds_left)) = self.observed_lease
        {
            let sampled = self.monotonic.now();
            let at_gate = self.lease.publication_now().map_err(Fault::Lease)?;
            let remaining = seconds_left.saturating_sub(at_gate.saturating_sub(planned_at));
            if let Some(bound) =
                sampled.checked_add(Duration::from_secs(remaining.saturating_sub(1)))
            {
                self.publication_deadline = self.publication_deadline.min(bound);
            }
            self.missed_gate = self.monotonic.now() >= self.publication_deadline;
        }
        Ok(self.missed_gate)
    }
}

/// Run one supervised renewal cycle of every member of `claimant` for `ttl`
/// seconds, as `with --renew` runs it: read one root, plan
/// [`plan_renewal`], and publish it with the root comparison every writer
/// uses, replanning a lost comparison up to 200 attempts in all. The cycle
/// uses the earlier of `deadline` on `monotonic` and a conservative bound
/// from the earliest expiry in the observed records. A cycle that reaches
/// that bound before it starts publication writes no root and is
/// [`Renewed::Lost`] if its last read shows a loss, otherwise
/// [`Renewed::Late`]. An in-flight Git call is subject to the deadline, but
/// its ref update and the caller's deadline check are separate operations.
/// If success is observed at or after the bound, the cycle is also late.
/// Nothing runs after this returns, so no
/// renewal can publish once the caller has stopped calling it.
///
/// # Errors
///
/// Returns an [`AdmitError`] when a root cannot be read, a write fails (a
/// publication killed at the deadline among them), the lease clock fails,
/// or every attempt loses its root comparison ([`AdmitError::Transaction`]):
/// each an operational failure of the cycle.
pub fn renew(
    source: &dyn Source,
    backend: &dyn Backend,
    monotonic: &dyn Clock,
    lease: &mut dyn Lease,
    claimant: &Claimant,
    ttl: u64,
    deadline: Instant,
) -> Result<Renewed, AdmitError> {
    let watched = PublicationWatch::new(backend);
    let mut renewal = Renewal {
        claimant,
        ttl,
        lease,
        monotonic,
        cycle_deadline: deadline,
        sampled: monotonic.now(),
        publication_deadline: deadline,
        observed_lease: None,
        missed_gate: false,
    };
    let outcome = commit(
        source,
        &watched,
        monotonic,
        RetryPolicy::REPLAN,
        SplitMix64::from_entropy(),
        &mut renewal,
    );
    match outcome {
        Ok(Committed::Published { .. }) if monotonic.now() >= renewal.publication_deadline => {
            Ok(Renewed::Late)
        }
        Ok(Committed::Published { root, .. }) => Ok(Renewed::Renewed { root: Some(root) }),
        // A pause after the snapshot's time sample can consume the budget
        // during planning. Classify that loss against a fresh, read-only root.
        Ok(Committed::Refused(Renewed::Late)) if !renewal.missed_gate => {
            match reverify(source, monotonic, lease, claimant)? {
                Reverified::Lost(losses) => Ok(Renewed::Lost(losses)),
                Reverified::Owned(_) => Ok(Renewed::Late),
            }
        }
        Ok(Committed::Refused(value)) => Ok(value),
        Err(error) => Err(commit_error(error, watched.was_uncertain(), fault)),
    }
}

/// The cleanup writer: release whatever the claimant still holds.
struct Cleanup<'c, 'l> {
    claimant: &'c Claimant,
    lease: &'l mut dyn Lease,
}

impl Planner for Cleanup<'_, '_> {
    type Value = Released;
    type Error = Fault;

    fn now(&mut self) -> Result<u64, Fault> {
        self.lease.now().map_err(Fault::Lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Released>, Fault> {
        let lease = &mut *self.lease;
        let mut generation = || lease.generation(now);
        let planned =
            plan_cleanup(state, self.claimant, now, &mut generation, hash).map_err(Fault::Plan)?;
        let value = Released {
            root: None,
            paths: planned.paths,
            slots: planned.slots,
            losses: planned.losses,
        };
        Ok(if planned.plan.transitions().next().is_none() {
            Pass::Refused(value)
        } else {
            Pass::Publish {
                plan: planned.plan,
                blobs: planned.blobs,
                value,
            }
        })
    }

    fn gate(&mut self, gate: Gate) {
        self.lease.gate(gate);
    }
}

/// Release every member `claimant` still holds, live or expired, in one
/// publication guarded by its acquisition, as `with_cleanup` does: a member
/// that is missing or holds another acquisition is left as it is. No
/// deadline bounds it; at most 200 publication attempts do. Pass an
/// [`Owned`] handle's [`Owned::claimant`], or after an uncertain admission
/// the request's [`AdmissionRequest::claimant`].
///
/// # Errors
///
/// Returns an [`AdmitError`] when a root cannot be read, a write fails, or
/// every attempt loses its root comparison ([`AdmitError::Transaction`]).
pub fn release(
    source: &dyn Source,
    backend: &dyn Backend,
    monotonic: &dyn Clock,
    lease: &mut dyn Lease,
    claimant: &Claimant,
) -> Result<Released, AdmitError> {
    let watched = PublicationWatch::new(backend);
    let mut cleanup = Cleanup { claimant, lease };
    let outcome = commit(
        source,
        &watched,
        monotonic,
        RetryPolicy::REPLAN,
        SplitMix64::from_entropy(),
        &mut cleanup,
    );
    match outcome {
        Ok(Committed::Published { root, value }) => Ok(Released {
            root: Some(root),
            ..value
        }),
        Ok(Committed::Refused(value)) => Ok(value),
        Err(error) => Err(commit_error(error, watched.was_uncertain(), fault)),
    }
}
