//! The one acquire-and-wait loop (git-stunts/locks#14): every waiting
//! admission of the preview, `sem acquire --wait` and the admission API
//! ([`crate::admit`]), runs its passes through [`acquire_and_wait`].
//!
//! It implements the admission rules of `docs/decisions/reservation-lifecycle.md`
//! (git-stunts/locks#138) as `with_wait`, `sem_acquire_with_wait`,
//! `replan_allowed` and `pause_then_sample` in `lib/160-with.sh` do. The
//! waiting clock is sampled in whole seconds at the start of admission, after
//! each refused pass, at the end of each pause, and before each replan in a
//! pass after the first. With `D = start + wait`:
//!
//! 1. The first pass always runs to its end, up to the writer's 200
//!    publication attempts; the deadline does not cut it short.
//! 2. After a refused pass sampled at `s`, admission ends with that refusal
//!    when `s >= D`; otherwise it pauses until the waiting clock reads `s + 1`.
//! 3. A sample `t` at the end of the pause past `D` ends admission with the
//!    refusal last observed; otherwise the next pass starts.
//! 4. In a pass after the first, a replan after a lost root comparison starts
//!    only while a sample taken before it is not past `D`; otherwise admission
//!    ends with the refusal of the previous pass.
//!
//! A sample earlier than the previous one is a [`ClockFault::Backwards`] before
//! the next pass or replan, and nothing more is attempted. Beside the waiting
//! clock, a monotonic backstop ends the wait with the refusal last observed once
//! `wait + 1` seconds of monotonic time have passed since admission started,
//! checked at the same points, as the decision requires of Rust only.

use std::time::{Duration, Instant, SystemTime};

use crate::commit::{Gate, Pass, Planner};
use crate::retry::Clock;
use crate::{State, WriteError};

/// Why the waiting clock stopped the wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClockFault {
    /// A sample was earlier than the sample before it.
    Backwards,
    /// The clock could not be read; the detail says why.
    Unreadable(String),
    /// `start + wait` passes `INTEGER_MAX`; the sample at the start is kept.
    Range(u64),
}

/// The waiting clock: whole Unix seconds of the wall clock, or of a test clock.
pub trait WaitClock {
    /// One sample.
    ///
    /// # Errors
    ///
    /// A [`ClockFault::Unreadable`] when the clock cannot be read.
    fn sample(&mut self) -> Result<u64, ClockFault>;

    /// Let the clock pass from the sample `from` to `target`, one second
    /// later. On the wall clock this is a relative pause with no sample in it;
    /// a test clock is polled until it reads `target`.
    ///
    /// # Errors
    ///
    /// A [`ClockFault`] when a test clock reads earlier than `from` or cannot
    /// be read while it is polled.
    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault>;
}

/// The system wall clock and one-second relative pauses.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWaitClock;

impl WaitClock for SystemWaitClock {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|elapsed| elapsed.as_secs())
            .filter(|seconds| *seconds <= INTEGER_MAX)
            .ok_or_else(|| {
                ClockFault::Unreadable(
                    "system clock must return a nonnegative signed 64-bit decimal epoch".to_owned(),
                )
            })
    }

    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault> {
        std::thread::sleep(Duration::from_secs(target.saturating_sub(from)));
        Ok(())
    }
}

/// The largest epoch and deadline, `INTEGER_MAX`.
const INTEGER_MAX: u64 = i64::MAX.unsigned_abs();

/// The deadline state one pass consults before each replan.
pub struct Deadline<'c> {
    clock: &'c mut dyn WaitClock,
    monotonic: &'c dyn Clock,
    backstop: Option<Instant>,
    /// `D`: the last second in which a pass or replan may start.
    last_second: u64,
    previous: u64,
    first: bool,
    stopped: bool,
    fault: Option<ClockFault>,
}

impl Deadline<'_> {
    /// Whether the pass may replan after a lost root comparison. In the first
    /// pass it always may; afterwards only while a fresh sample is not past
    /// the deadline and the backstop has not passed. A refusal is final for
    /// this pass: the pass must end without another attempt.
    pub fn replan(&mut self) -> bool {
        if self.first {
            return true;
        }
        if !self.stopped {
            match self.next_sample() {
                Ok(at) => self.stopped = at > self.last_second || self.backstop_passed(),
                Err(fault) => {
                    self.fault = Some(fault);
                    self.stopped = true;
                }
            }
        }
        !self.stopped
    }

    /// Whether this is the first pass.
    #[must_use]
    pub const fn first_pass(&self) -> bool {
        self.first
    }

    fn next_sample(&mut self) -> Result<u64, ClockFault> {
        let at = self.clock.sample()?;
        if at < self.previous {
            return Err(ClockFault::Backwards);
        }
        self.previous = at;
        Ok(at)
    }

    fn backstop_passed(&self) -> bool {
        self.backstop
            .is_some_and(|backstop| self.monotonic.now() >= backstop)
    }
}

/// How one pass ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PassEnd<T> {
    /// Every requested member was published.
    Admitted(T),
    /// A requested member is held or missing, or every attempt lost its root
    /// comparison: another pass may follow.
    Refused(T),
    /// An error ends admission at once.
    Failed(T),
}

/// How admission ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waited<T> {
    /// A pass published every requested member.
    Admitted(T),
    /// The deadline or the backstop passed: the refusal last observed.
    Refused(T),
    /// A pass failed: its error.
    Failed(T),
    /// The waiting clock stopped the wait; nothing more was attempted.
    Clock(ClockFault),
}

/// Run `pass` until it admits, fails, or the deadline `wait` seconds after the
/// first sample of `clock` passes, as the module documentation describes.
/// `monotonic` measures the backstop. `pass` gets the [`Deadline`] it must
/// consult before each replan; [`Deadlined`] does that for a [`Planner`].
#[must_use]
pub fn acquire_and_wait<T>(
    wait: u64,
    clock: &mut dyn WaitClock,
    monotonic: &dyn Clock,
    mut pass: impl FnMut(&mut Deadline<'_>) -> PassEnd<T>,
) -> Waited<T> {
    let start = match clock.sample() {
        Ok(start) => start,
        Err(fault) => return Waited::Clock(fault),
    };
    let Some(deadline) = start.checked_add(wait).filter(|at| *at <= INTEGER_MAX) else {
        return Waited::Clock(ClockFault::Range(start));
    };
    let started = monotonic.now();
    let backstop = wait
        .checked_add(1)
        .and_then(|seconds| started.checked_add(Duration::from_secs(seconds)));
    let mut gate = Deadline {
        clock,
        monotonic,
        backstop,
        last_second: deadline,
        previous: start,
        first: true,
        stopped: false,
        fault: None,
    };
    let mut last: Option<T> = None;
    loop {
        let end = pass(&mut gate);
        if let Some(fault) = gate.fault.take() {
            return Waited::Clock(fault);
        }
        if gate.stopped
            && let Some(last) = last
        {
            return Waited::Refused(last);
        }
        let refusal = match end {
            PassEnd::Admitted(value) => return Waited::Admitted(value),
            PassEnd::Failed(value) => return Waited::Failed(value),
            PassEnd::Refused(value) => value,
        };
        let at = match gate.next_sample() {
            Ok(at) => at,
            Err(fault) => return Waited::Clock(fault),
        };
        if at >= deadline || gate.backstop_passed() {
            return Waited::Refused(refusal);
        }
        // `at < deadline <= INTEGER_MAX`, so the target is in range.
        if let Err(fault) = gate.clock.pause(at, at.saturating_add(1)) {
            return Waited::Clock(fault);
        }
        let after = match gate.next_sample() {
            Ok(after) => after,
            Err(fault) => return Waited::Clock(fault),
        };
        if after > deadline || gate.backstop_passed() {
            return Waited::Refused(refusal);
        }
        last = Some(refusal);
        gate.first = false;
        gate.stopped = false;
    }
}

/// Why a [`Deadlined`] planner stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped<E> {
    /// The deadline (or the waiting clock) refused a replan.
    Deadline,
    /// The wrapped writer's own error.
    Writer(E),
}

/// A [`Planner`] whose replans ask a pass's [`Deadline`] first.
pub struct Deadlined<'p, 'g, 'c, P> {
    planner: &'p mut P,
    gate: &'g mut Deadline<'c>,
}

impl<'p, 'g, 'c, P> Deadlined<'p, 'g, 'c, P> {
    /// `planner`, whose replans `gate` bounds.
    #[must_use]
    pub const fn new(planner: &'p mut P, gate: &'g mut Deadline<'c>) -> Self {
        Self { planner, gate }
    }
}

impl<P: Planner> Planner for Deadlined<'_, '_, '_, P> {
    type Value = P::Value;
    type Error = Stopped<P::Error>;

    fn now(&mut self) -> Result<u64, Self::Error> {
        self.planner.now().map_err(Stopped::Writer)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Self::Value>, Self::Error> {
        self.planner.plan(state, now, hash).map_err(Stopped::Writer)
    }

    fn paths(&self) -> Vec<String> {
        self.planner.paths()
    }

    fn accept_blob_write(
        &self,
        planned: &str,
        written: &str,
        value: &mut Self::Value,
    ) -> Result<(), WriteError> {
        self.planner.accept_blob_write(planned, written, value)
    }

    fn gate(&mut self, gate: Gate) {
        self.planner.gate(gate);
    }

    fn deadline(&self) -> Option<Instant> {
        self.planner.deadline()
    }

    fn publication_late(&mut self, deadline_reached: bool) -> Result<bool, Self::Error> {
        self.planner
            .publication_late(deadline_reached)
            .map_err(Stopped::Writer)
    }

    fn replan(&mut self) -> Result<(), Self::Error> {
        if self.gate.replan() {
            self.planner.replan().map_err(Stopped::Writer)
        } else {
            Err(Stopped::Deadline)
        }
    }
}
