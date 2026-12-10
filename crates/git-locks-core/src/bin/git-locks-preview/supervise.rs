//! The `with` supervisor's lifecycle state machine and its one event loop
//! (git-stunts/locks#265), in safe Rust. The process operations come through
//! [`Supervised`], which the Unix boundary implements for a spawned child and
//! the unit tests implement with a script.
//!
//! The child leads its own process group. While it runs, every INT or TERM
//! the wrapper receives is forwarded to that group. Once the child has exited
//! or a signal has arrived, the supervisor stops the group as
//! `with_stop_child` does: INT (after an INT) or TERM, then CONT so a stopped
//! member acts on it; it then waits until no member remains, and after a
//! two-second grace on the monotonic clock sends KILL. The child's own status
//! is its exit code, or 128 plus the signal that ended it, as a shell reports
//! it. With `--renew` (git-stunts/locks#78), the same loop runs each renewal
//! cycle when it falls due while the child runs ([`Renewal`]); a cycle that
//! finds a loss or fails stops the group as a TERM would.
//!
//! Terminal ownership (git-stunts/locks#266) is part of the same machine.
//! The child is launched in the terminal's foreground when the wrapper's
//! group holds it ([`crate::unix`], launch ordering). Then:
//!
//! - When the child has ended, the terminal goes back to the wrapper's group
//!   before the group is told to stop and before any line is printed.
//! - When the child stops on SIGTTIN or SIGTTOU while the wrapper's group
//!   holds the foreground (a wrapper started with `&` and later brought to
//!   the foreground), the wrapper hands it the terminal and continues it.
//! - Any other child stop (Ctrl-Z, SIGSTOP, or a terminal stop while the
//!   wrapper is in the background), or TSTP to the wrapper, stops the whole
//!   command group first. The terminal goes back to the wrapper's group
//!   and the wrapper stops with its reservations held. When the wrapper is
//!   continued it hands the terminal to the child only if its group holds
//!   the foreground again (`fg`, not `bg`), then continues the group.
//! - Every exit of supervision, failures included, gives the terminal back.
//!
//! The terminal moves only between the wrapper's group and the child's, and
//! never away from a group the wrapper did not hand it to. There is no
//! second loop.

use std::io;
use std::time::{Duration, Instant};

use git_locks_core::Clock;

use crate::unix::{GroupSignal, Signal, Stop};

/// How long the group has to end after it is told to stop.
pub(crate) const GRACE: Duration = Duration::from_secs(2);

/// How often a stopping group is checked for remaining members.
const TICK: Duration = Duration::from_millis(20);

/// The process operations the supervisor needs.
pub(crate) trait Supervised {
    /// The child's status if it has ended, reaping it; `None` while it runs.
    ///
    /// # Errors
    ///
    /// The status could not be read.
    fn try_exit(&mut self) -> io::Result<Option<i32>>;

    /// Wait for the child to end and reap it.
    ///
    /// # Errors
    ///
    /// The status could not be read.
    fn wait_exit(&mut self) -> io::Result<i32>;

    /// Send `signal` to the child's group: `Ok(false)` when it has no member.
    ///
    /// # Errors
    ///
    /// The signal could not be sent.
    fn signal_group(&mut self, signal: GroupSignal) -> io::Result<bool>;

    /// Sleep until a signal arrives or `timeout` passes (`None`: none), and
    /// return the INT and TERM received meanwhile.
    ///
    /// # Errors
    ///
    /// The wait failed.
    fn wait_event(&mut self, timeout: Option<Duration>) -> io::Result<Vec<Signal>>;

    /// How the child has stopped since the last call, if it has; the stop
    /// is consumed.
    ///
    /// # Errors
    ///
    /// The child's state could not be read.
    fn stopped(&mut self) -> io::Result<Option<Stop>>;

    /// Consume a TSTP request sent to the wrapper itself.
    fn take_stop_request(&mut self) -> bool;

    /// Stop the wrapper until it is continued.
    ///
    /// # Errors
    ///
    /// The wrapper could not stop itself.
    fn suspend(&mut self) -> io::Result<()>;

    /// Whether the wrapper's group holds the terminal's foreground; false
    /// without a terminal.
    fn owns_terminal(&mut self) -> bool;

    /// Give the terminal's foreground to the child's group: whether it now
    /// holds it. A child that still lacks it stops again on its next
    /// terminal access.
    fn hand_terminal(&mut self) -> bool;

    /// Give the terminal's foreground back to the wrapper's group if the
    /// child's group holds it. Best effort: there is nothing more to do for a
    /// terminal that refuses (one that hung up).
    fn reclaim_terminal(&mut self);
}

/// The opt-in renewal of `with --renew` (git-stunts/locks#78), which the
/// event loop runs between its waits while the child runs. Its cycles run in
/// the loop, one at a time, so none is in flight once the loop has moved on
/// and none can publish after supervision returns.
pub(crate) trait Renewal {
    /// Whether a cycle is due at `now`.
    fn due(&mut self, now: Instant) -> bool;

    /// How long the loop may wait at `now` before it asks [`Renewal::due`]
    /// again; `None` to wait for an event alone.
    fn wake(&mut self, now: Instant) -> Option<Duration>;

    /// Run one cycle: `false` when it found a loss or failed, and renewal
    /// has stopped; the supervisor then stops the child's group.
    fn renew(&mut self) -> bool;
}

/// No renewal: `with` without `--renew`.
pub(crate) struct Manual;

impl Renewal for Manual {
    fn due(&mut self, _now: Instant) -> bool {
        false
    }

    fn wake(&mut self, _now: Instant) -> Option<Duration> {
        None
    }

    fn renew(&mut self) -> bool {
        true
    }
}

/// The supervisor's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The child runs; signals are forwarded as they arrive.
    Running,
    /// The group was told to stop; KILL at the instant.
    Stopping(Instant),
}

/// How supervision ended.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ended {
    /// The child's status.
    pub(crate) status: i32,
    /// The last INT or TERM forwarded, if any.
    pub(crate) signal: Option<Signal>,
}

/// Why supervision failed, and the child's status if it was reaped.
#[derive(Debug)]
pub(crate) struct Failed {
    /// The process operation that failed.
    pub(crate) error: io::Error,
    /// The child's status, which a launched child always has once reaped.
    pub(crate) status: Option<i32>,
}

/// Supervise a launched child until it and its group are gone.
///
/// # Errors
///
/// A process operation failed. The group has then been sent KILL and the
/// child reaped (as far as the operating system allowed), so nothing of it
/// outlives the error; [`Failed::status`] holds its status.
pub(crate) fn supervise(
    target: &mut dyn Supervised,
    clock: &dyn Clock,
    renewal: &mut dyn Renewal,
) -> Result<Ended, Failed> {
    let mut status = None;
    let mut signal = None;
    let ran = run(target, clock, renewal, &mut status, &mut signal);
    target.reclaim_terminal();
    if let Err(error) = ran {
        let _ = target.signal_group(GroupSignal::Kill);
        if status.is_none() {
            status = target.wait_exit().ok();
        }
        return Err(Failed { error, status });
    }
    let status = match status {
        Some(status) => status,
        None => target.wait_exit().map_err(|error| Failed {
            error,
            status: None,
        })?,
    };
    Ok(Ended { status, signal })
}

fn run(
    target: &mut dyn Supervised,
    clock: &dyn Clock,
    renewal: &mut dyn Renewal,
    status: &mut Option<i32>,
    signal: &mut Option<Signal>,
) -> io::Result<()> {
    let mut phase = Phase::Running;
    let mut lost = false;
    loop {
        if status.is_none() {
            *status = target.try_exit()?;
            if status.is_some() {
                // The terminal returns before the group is told to stop.
                target.reclaim_terminal();
            }
        }
        let running = phase == Phase::Running && status.is_none() && signal.is_none() && !lost;
        let stop = if running {
            let child = target.stopped()?;
            if target.take_stop_request() {
                Some(Stop::Other)
            } else {
                child
            }
        } else {
            None
        };
        if let Some(stop) = stop {
            // A wrapper brought to the foreground after its child stopped on
            // the terminal in the background hands over and goes on. A second
            // terminal stop finds the child's group in the foreground, and a
            // refused handoff leaves it without, so either takes the
            // suspending path: this never loops.
            let handed = stop == Stop::Terminal && target.owns_terminal() && target.hand_terminal();
            if !handed {
                // The leader may have stopped on its own, or the wrapper
                // may have received TSTP while the group is still running.
                target.signal_group(GroupSignal::Suspend)?;
                target.reclaim_terminal();
                target.suspend()?;
                if target.owns_terminal() {
                    let _ = target.hand_terminal();
                }
            }
            target.signal_group(GroupSignal::Continue)?;
            continue;
        }
        // A renewal runs only while the child runs and nothing has asked it
        // to stop; an exit or a signal seen first ends renewal unrun. A cycle
        // that finds a loss or fails stops the group as a signal would.
        if running && renewal.due(clock.now()) {
            lost = !renewal.renew();
            continue;
        }
        if phase == Phase::Running && (status.is_some() || signal.is_some() || lost) {
            let stop = if *signal == Some(Signal::Interrupt) {
                Signal::Interrupt
            } else {
                Signal::Terminate
            };
            // The grace starts before the group is told to stop, so a member
            // that sees the signal sees a running grace.
            let now = clock.now();
            phase = Phase::Stopping(now.checked_add(GRACE).unwrap_or(now));
            target.signal_group(GroupSignal::Forward(stop))?;
            target.signal_group(GroupSignal::Continue)?;
        }
        if let Phase::Stopping(kill_at) = phase {
            // A child not yet reaped keeps its group alive, so an empty group
            // means the child's status is in hand.
            if status.is_some() && !target.signal_group(GroupSignal::Probe)? {
                return Ok(());
            }
            if clock.now() >= kill_at {
                target.signal_group(GroupSignal::Kill)?;
                return Ok(());
            }
        }
        let timeout = match phase {
            Phase::Running => renewal.wake(clock.now()),
            Phase::Stopping(_) => Some(TICK),
        };
        for received in target.wait_event(timeout)? {
            *signal = Some(received);
            target.signal_group(GroupSignal::Forward(received))?;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::io;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use git_locks_core::Clock;

    use super::{Ended, GRACE, Manual, Renewal, Supervised, supervise};
    use crate::unix::{GroupSignal, Signal, Stop};

    /// A clock that moves only when a test step says so.
    struct Fake {
        start: Instant,
        offset: Mutex<Duration>,
    }

    impl Fake {
        fn elapsed(&self) -> Duration {
            *self.offset.lock().unwrap()
        }
    }

    impl Clock for Fake {
        fn now(&self) -> Instant {
            self.start + self.elapsed()
        }

        fn sleep(&self, duration: Duration) {
            *self.offset.lock().unwrap() += duration;
        }
    }

    /// One scripted event loop turn.
    enum Step {
        /// The child is still running at this turn.
        Running,
        /// The child exits with this status at this turn.
        Exits(i32),
        /// These signals arrive at this turn.
        Signals(Vec<Signal>),
        /// The clock moves on by this much at this turn.
        Advance(Duration),
        /// The wait fails.
        Fails,
        /// The child stops this way at this turn.
        Stops(Stop),
        /// Only the wrapper receives a stop request.
        RequestStop,
    }

    /// Which group holds the terminal's foreground.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Holder {
        /// There is no terminal.
        Nobody,
        Wrapper,
        Child,
        /// The caller's shell, after it saw the wrapper stop.
        Shell,
    }

    /// What the supervisor did, in order.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Act {
        Sent(GroupSignal),
        Suspend,
        Hand,
        Reclaim,
    }

    enum PendingStop {
        Child(Stop),
        Wrapper,
    }

    struct Script<'c> {
        clock: &'c Fake,
        steps: VecDeque<Step>,
        exited: Option<i32>,
        /// Members of the group besides the child, until they get this signal.
        members_until: Option<GroupSignal>,
        members: bool,
        sent: Vec<GroupSignal>,
        waited: bool,
        stop: Option<PendingStop>,
        suspended: usize,
        /// The terminal's foreground.
        foreground: Holder,
        /// Who holds the foreground when the stopped wrapper is continued:
        /// the wrapper after `fg`, the shell after `bg`.
        resumed_by: Holder,
        /// The foreground at each suspension.
        held_at_suspend: Vec<Holder>,
        acts: Vec<Act>,
        /// Whether the terminal refuses every handoff.
        refuses: bool,
    }

    impl Supervised for Script<'_> {
        fn stopped(&mut self) -> io::Result<Option<Stop>> {
            if let Some(PendingStop::Child(stop)) = self.stop {
                self.stop = None;
                Ok(Some(stop))
            } else {
                Ok(None)
            }
        }

        fn take_stop_request(&mut self) -> bool {
            if let Some(PendingStop::Wrapper) = self.stop {
                self.stop = None;
                true
            } else {
                false
            }
        }

        fn suspend(&mut self) -> io::Result<()> {
            self.suspended += 1;
            self.acts.push(Act::Suspend);
            self.held_at_suspend.push(self.foreground);
            if self.foreground != Holder::Nobody {
                self.foreground = self.resumed_by;
            }
            Ok(())
        }

        fn owns_terminal(&mut self) -> bool {
            self.foreground == Holder::Wrapper
        }

        fn hand_terminal(&mut self) -> bool {
            self.acts.push(Act::Hand);
            if self.refuses {
                return false;
            }
            self.foreground = Holder::Child;
            true
        }

        fn reclaim_terminal(&mut self) {
            if self.foreground == Holder::Child {
                self.acts.push(Act::Reclaim);
                self.foreground = Holder::Wrapper;
            }
        }

        fn try_exit(&mut self) -> io::Result<Option<i32>> {
            Ok(self.exited)
        }

        fn wait_exit(&mut self) -> io::Result<i32> {
            self.waited = true;
            Ok(self.exited.unwrap_or(137))
        }

        fn signal_group(&mut self, signal: GroupSignal) -> io::Result<bool> {
            if signal != GroupSignal::Probe {
                self.sent.push(signal);
                self.acts.push(Act::Sent(signal));
            }
            if self.members_until == Some(signal) || signal == GroupSignal::Kill {
                self.members = false;
            }
            Ok(self.members || self.exited.is_none())
        }

        fn wait_event(&mut self, _timeout: Option<Duration>) -> io::Result<Vec<Signal>> {
            match self.steps.pop_front() {
                Some(Step::Running) | None => Ok(Vec::new()),
                Some(Step::Exits(status)) => {
                    self.exited = Some(status);
                    Ok(Vec::new())
                }
                Some(Step::Signals(signals)) => Ok(signals),
                Some(Step::Advance(by)) => {
                    self.clock.sleep(by);
                    Ok(Vec::new())
                }
                Some(Step::Fails) => Err(io::Error::other("poll failed")),
                Some(Step::Stops(stop)) => {
                    self.stop = Some(PendingStop::Child(stop));
                    Ok(Vec::new())
                }
                Some(Step::RequestStop) => {
                    self.stop = Some(PendingStop::Wrapper);
                    Ok(Vec::new())
                }
            }
        }
    }

    fn script(clock: &Fake, steps: Vec<Step>) -> Script<'_> {
        Script {
            clock,
            steps: steps.into(),
            exited: None,
            members_until: Some(GroupSignal::Forward(Signal::Terminate)),
            members: false,
            sent: Vec::new(),
            waited: false,
            stop: None,
            suspended: 0,
            foreground: Holder::Nobody,
            resumed_by: Holder::Wrapper,
            held_at_suspend: Vec::new(),
            acts: Vec::new(),
            refuses: false,
        }
    }

    /// A script whose child was launched in the terminal's foreground.
    fn in_terminal(clock: &Fake, steps: Vec<Step>) -> Script<'_> {
        let mut target = script(clock, steps);
        target.foreground = Holder::Child;
        target
    }

    fn clock() -> Fake {
        Fake {
            start: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
        }
    }

    #[test]
    fn a_child_that_exits_alone_ends_with_its_status() {
        let clock = clock();
        let mut target = script(&clock, vec![Step::Running, Step::Exits(17)]);
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(
            ended,
            Ended {
                status: 17,
                signal: None
            }
        );
        assert_eq!(clock.elapsed(), Duration::ZERO);
        // The remaining group is told to stop, as with_stop_child does.
        assert_eq!(
            target.sent,
            [
                GroupSignal::Forward(Signal::Terminate),
                GroupSignal::Continue
            ]
        );
    }

    #[test]
    fn a_background_member_that_ignores_term_is_killed_after_the_grace() {
        let clock = clock();
        let mut target = script(
            &clock,
            vec![
                Step::Exits(0),
                Step::Advance(Duration::from_millis(1_999)),
                Step::Running,
                Step::Advance(Duration::from_millis(1)),
            ],
        );
        target.members = true;
        target.members_until = None;
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 0);
        assert_eq!(target.sent.last(), Some(&GroupSignal::Kill));
        assert!(clock.elapsed() >= GRACE);
    }

    #[test]
    fn parity_cancel_child_forwards_the_signal_then_stops_the_group() {
        for (signal, status) in [(Signal::Interrupt, 130), (Signal::Terminate, 143)] {
            let clock = clock();
            let mut target = script(
                &clock,
                vec![Step::Signals(vec![signal]), Step::Exits(status)],
            );
            let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
            assert_eq!(
                ended,
                Ended {
                    status,
                    signal: Some(signal)
                }
            );
            assert_eq!(
                target.sent,
                [
                    GroupSignal::Forward(signal),
                    GroupSignal::Forward(signal),
                    GroupSignal::Continue
                ]
            );
        }
    }

    #[test]
    fn a_term_resistant_child_is_killed_after_the_grace_and_reaped() {
        let clock = clock();
        let mut target = script(
            &clock,
            vec![Step::Signals(vec![Signal::Terminate]), Step::Advance(GRACE)],
        );
        target.members_until = None;
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.signal, Some(Signal::Terminate));
        assert_eq!(target.sent.last(), Some(&GroupSignal::Kill));
        assert!(target.waited, "the killed child was not reaped");
    }

    #[test]
    fn a_failed_wait_kills_and_reaps_the_child_before_returning() {
        let clock = clock();
        let mut target = script(&clock, vec![Step::Fails]);
        let failed = supervise(&mut target, &clock, &mut Manual).unwrap_err();
        assert_eq!(target.sent, [GroupSignal::Kill]);
        assert!(target.waited, "the child outlived the failure");
        // A launched child has a status once reaped, never null.
        assert_eq!(failed.status, Some(137));
    }

    #[test]
    fn a_stopped_child_stops_the_wrapper_and_resumes_with_it() {
        let clock = clock();
        let mut target = script(&clock, vec![Step::Stops(Stop::Other), Step::Exits(4)]);
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 4);
        assert_eq!(target.suspended, 1);
        assert_eq!(
            target.acts[..3],
            [
                Act::Sent(GroupSignal::Suspend),
                Act::Suspend,
                Act::Sent(GroupSignal::Continue),
            ]
        );
        // Without a terminal nothing is handed or reclaimed.
        assert!(
            !target
                .acts
                .iter()
                .any(|act| matches!(act, Act::Hand | Act::Reclaim))
        );
    }

    #[test]
    fn a_wrapper_stop_request_suspends_the_command_group_before_the_wrapper() {
        let clock = clock();
        let mut target = in_terminal(&clock, vec![Step::RequestStop, Step::Exits(4)]);
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 4);
        assert_eq!(ended.signal, None);
        assert_eq!(
            target.acts[..5],
            [
                Act::Sent(GroupSignal::Suspend),
                Act::Reclaim,
                Act::Suspend,
                Act::Hand,
                Act::Sent(GroupSignal::Continue),
            ]
        );
    }

    #[test]
    fn the_terminal_returns_before_the_group_is_told_to_stop() {
        let clock = clock();
        let mut target = in_terminal(&clock, vec![Step::Exits(17)]);
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 17);
        assert_eq!(
            target.acts[..2],
            [
                Act::Reclaim,
                Act::Sent(GroupSignal::Forward(Signal::Terminate))
            ]
        );
        assert_eq!(target.foreground, Holder::Wrapper);
    }

    #[test]
    fn ctrl_z_then_fg_returns_the_terminal_and_hands_it_back() {
        let clock = clock();
        let mut target = in_terminal(&clock, vec![Step::Stops(Stop::Other), Step::Exits(17)]);
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 17);
        // The caller's shell finds the terminal with the wrapper's group
        // when the wrapper stops, and the child gets it before it continues.
        assert_eq!(target.held_at_suspend, [Holder::Wrapper]);
        assert_eq!(
            target.acts[..5],
            [
                Act::Sent(GroupSignal::Suspend),
                Act::Reclaim,
                Act::Suspend,
                Act::Hand,
                Act::Sent(GroupSignal::Continue)
            ]
        );
        assert_eq!(target.foreground, Holder::Wrapper);
    }

    #[test]
    fn ctrl_z_then_bg_continues_the_child_without_the_terminal() {
        let clock = clock();
        let mut target = in_terminal(&clock, vec![Step::Stops(Stop::Other), Step::Exits(0)]);
        target.resumed_by = Holder::Shell;
        supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(
            target.acts[..4],
            [
                Act::Sent(GroupSignal::Suspend),
                Act::Reclaim,
                Act::Suspend,
                Act::Sent(GroupSignal::Continue),
            ]
        );
        // The shell keeps the terminal when the child ends.
        assert!(!target.acts.contains(&Act::Hand));
        assert_eq!(target.foreground, Holder::Shell);
    }

    #[test]
    fn a_terminal_stop_after_the_wrapper_was_foregrounded_hands_over_at_once() {
        // `with ... &`, then `fg` before the child reads the terminal: the
        // read stops it, and the wrapper, now in the foreground, hands over.
        let clock = clock();
        let mut target = script(&clock, vec![Step::Stops(Stop::Terminal), Step::Exits(17)]);
        target.foreground = Holder::Wrapper;
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 17);
        assert_eq!(target.suspended, 0);
        assert_eq!(
            target.acts[..3],
            [Act::Hand, Act::Sent(GroupSignal::Continue), Act::Reclaim]
        );
    }

    #[test]
    fn a_terminal_stop_in_the_background_stops_the_wrapper_until_fg() {
        let clock = clock();
        let mut target = script(
            &clock,
            vec![
                Step::Stops(Stop::Terminal),
                Step::Stops(Stop::Terminal),
                Step::Exits(17),
            ],
        );
        target.foreground = Holder::Shell;
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 17);
        // The first stop suspends the background wrapper; `fg` gives the
        // wrapper the terminal, which it hands on. A second terminal stop
        // finds the child in the foreground and suspends again, so a child
        // that cannot use the terminal never spins the loop.
        assert_eq!(target.suspended, 2);
        assert_eq!(target.held_at_suspend, [Holder::Shell, Holder::Wrapper]);
        assert_eq!(
            target.acts[..4],
            [
                Act::Sent(GroupSignal::Suspend),
                Act::Suspend,
                Act::Hand,
                Act::Sent(GroupSignal::Continue),
            ]
        );
    }

    #[test]
    fn a_refused_handoff_suspends_instead_of_spinning() {
        // The wrapper holds the foreground but the terminal refuses the
        // handoff: each terminal stop then stops the wrapper, never a loop of
        // hand-and-continue.
        let clock = clock();
        let mut target = script(
            &clock,
            vec![
                Step::Stops(Stop::Terminal),
                Step::Stops(Stop::Terminal),
                Step::Exits(1),
            ],
        );
        target.foreground = Holder::Wrapper;
        target.refuses = true;
        let ended = supervise(&mut target, &clock, &mut Manual).unwrap();
        assert_eq!(ended.status, 1);
        assert_eq!(target.suspended, 2);
        assert_eq!(
            target.acts[..5],
            [
                Act::Hand,
                Act::Sent(GroupSignal::Suspend),
                Act::Suspend,
                Act::Hand,
                Act::Sent(GroupSignal::Continue)
            ]
        );
    }

    #[test]
    fn a_failed_wait_returns_the_terminal() {
        let clock = clock();
        let mut target = in_terminal(&clock, vec![Step::Fails]);
        supervise(&mut target, &clock, &mut Manual).unwrap_err();
        assert_eq!(target.acts, [Act::Reclaim, Act::Sent(GroupSignal::Kill)]);
        assert_eq!(target.foreground, Holder::Wrapper);
    }

    /// A renewal due every second of the fake clock, whose cycles succeed
    /// until `fails_at`.
    struct Every<'c> {
        clock: &'c Fake,
        next: Duration,
        fails_at: Option<usize>,
        cycles: usize,
    }

    impl Every<'_> {
        fn new(clock: &Fake, fails_at: Option<usize>) -> Every<'_> {
            Every {
                clock,
                next: Duration::from_secs(1),
                fails_at,
                cycles: 0,
            }
        }
    }

    impl Renewal for Every<'_> {
        fn due(&mut self, _now: Instant) -> bool {
            self.clock.elapsed() >= self.next
        }

        fn wake(&mut self, _now: Instant) -> Option<Duration> {
            Some(self.next.saturating_sub(self.clock.elapsed()))
        }

        fn renew(&mut self) -> bool {
            self.cycles += 1;
            self.next += Duration::from_secs(1);
            self.fails_at != Some(self.cycles)
        }
    }

    #[test]
    fn renewal_runs_each_cycle_while_the_child_runs() {
        let clock = clock();
        let second = Duration::from_secs(1);
        let mut target = script(
            &clock,
            vec![
                Step::Advance(second),
                Step::Advance(second),
                Step::Advance(second),
                Step::Exits(5),
            ],
        );
        let mut renewal = Every::new(&clock, None);
        let ended = supervise(&mut target, &clock, &mut renewal).unwrap();
        assert_eq!(ended.status, 5);
        assert_eq!(renewal.cycles, 3);
        assert_eq!(
            target.sent,
            [
                GroupSignal::Forward(Signal::Terminate),
                GroupSignal::Continue
            ]
        );
    }

    #[test]
    fn a_failed_renewal_stops_the_group_and_returns_the_terminal() {
        let clock = clock();
        let second = Duration::from_secs(1);
        let mut target = in_terminal(
            &clock,
            vec![
                Step::Advance(second),
                Step::Advance(second),
                Step::Advance(second),
                Step::Exits(143),
            ],
        );
        let mut renewal = Every::new(&clock, Some(2));
        let ended = supervise(&mut target, &clock, &mut renewal).unwrap();
        assert_eq!(
            ended,
            Ended {
                status: 143,
                signal: None
            }
        );
        // The second cycle failed; the third second passed while stopping.
        assert_eq!(renewal.cycles, 2);
        assert_eq!(
            target.acts,
            [
                Act::Sent(GroupSignal::Forward(Signal::Terminate)),
                Act::Sent(GroupSignal::Continue),
                Act::Reclaim,
            ]
        );
        assert_eq!(target.foreground, Holder::Wrapper);
    }

    #[test]
    fn no_renewal_runs_once_the_child_has_exited_or_a_signal_arrived() {
        let clock = clock();
        let second = Duration::from_secs(1);
        let mut exited = script(&clock, vec![Step::Advance(second), Step::Exits(0)]);
        exited.exited = Some(0);
        let mut renewal = Every::new(&clock, None);
        supervise(&mut exited, &clock, &mut renewal).unwrap();
        assert_eq!(renewal.cycles, 0, "a cycle ran after the child exited");
        let clock = self::clock();
        let mut signalled = script(
            &clock,
            vec![
                Step::Signals(vec![Signal::Terminate]),
                Step::Advance(second),
                Step::Exits(143),
            ],
        );
        let mut renewal = Every::new(&clock, None);
        supervise(&mut signalled, &clock, &mut renewal).unwrap();
        assert_eq!(renewal.cycles, 0, "a cycle ran after TERM arrived");
    }
}
