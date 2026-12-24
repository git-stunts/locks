//! `with` (git-stunts/locks#265, on a terminal #266): admission, launch,
//! supervision and identity-guarded cleanup, as `cmd_with`
//! (`lib/160-with.sh`) runs them, with the crate's admission API
//! (git-stunts/locks#14) as the only implementation of admission,
//! reverification and release.
//!
//! The INT, TERM and CHLD handlers go in before admission. One acquisition
//! ID is drawn before the first pass. A signal ends a wait between passes;
//! a publication in flight is never interrupted, so cleanup always sees what
//! it may have published. After admission the acquisition is reverified,
//! and the command is launched only with the [`Owned`] handle that
//! reverification returns and only when no signal is pending. The command
//! runs in a process group of its own ([`crate::supervise`]), which gets the
//! terminal's foreground before it executes when the wrapper's group holds
//! it (git-stunts/locks#266; the launch ordering is in [`crate::unix`]), and
//! the terminal is back with the wrapper's group before any later line is
//! printed. Cleanup releases every member the acquisition still holds and
//! reports each member it no longer owns as `lost`.
//!
//! With `--renew` (git-stunts/locks#78) the supervisor's loop also renews
//! every member in one publication per cycle ([`Renewing`]). A cycle that
//! finds a member missing, superseded or expired, or fails, stops the
//! command's group (TERM, grace, KILL); cleanup then runs as above, and the
//! wrapper reports the loss or `with-failed` with reason `renewal` and exits
//! 125, unless INT or TERM to the wrapper keeps 130 or 143.
//!
//! Lines go to stderr as each step decides them; the command keeps its own
//! stdin, stdout and stderr. The exit statuses are those of
//! `docs/wrapper-lifetime.md`.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use git_locks_core::{
    AdmissionRefusal, AdmissionRequest, AdmitError, Admitted, Backend, Claimant, Clock, ClockFault,
    GIT_BUDGET, Gate, GitCli, Lease, Loss, Owned, Random, Refused, ReleaseDecision, Released,
    Renewed, Reverified, SemClaim, SemDecision, Source, SplitMix64, Store, WaitClock, admit,
    release, reverify,
};

use crate::claim::{Traced, claimed_line, new_acquisition, refusal_line, test_gate};
use crate::decision::{Decision, Reason};
use crate::environment::{self, Environment, Pace};
use crate::grammar::past_range;
use crate::lifecycle::release_line;
use crate::parse;
use crate::sem::{acquired_line, refused};
use crate::supervise::{Manual, Renewal, Supervised, supervise};
use crate::text::json_string;
use crate::unix::{
    self, Group, GroupSignal, LaunchGate, Signal, SignalChannel, SpawnError, Stop, Terminal,
};

/// Print one lifecycle line on stderr now.
fn say(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

/// Print every line of `decision` on stderr now.
fn say_all(decision: &Decision) {
    for (_, line) in &decision.lines {
        say(line);
    }
}

/// Run `with` against `store`.
pub(crate) fn run(with: &parse::With, environment: &Environment, store: PathBuf) -> Decision {
    let channel = match SignalChannel::install_with_stops() {
        Ok(channel) => channel,
        Err(error) => {
            return Decision::error(
                Reason::StoreWrite,
                &format!("cannot prepare the wrapper's signal channel: {error}"),
            );
        }
    };
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let monotonic = environment::monotonic(environment);
    let budgeted_store = budgeted(&store, &monotonic);
    let source = Traced::new(&budgeted_store, environment);
    let backend = GitCli::new(&store)
        .with_clock(Arc::clone(&monotonic))
        .with_budget(GIT_BUDGET);
    let mut lease = WithLease {
        environment,
        random: SplitMix64::from_entropy(),
        fault: None,
        monotonic: Arc::clone(&monotonic),
        sampled: None,
    };
    let Ok(now) = lease.now() else {
        return lease.fault.take().unwrap_or_else(clock_failure);
    };
    let request = admission_request(with, new_acquisition(&mut lease.random, now));
    let mut life = Life {
        job: with.claim.job.clone(),
        command_status: None,
    };
    let mut clock = Interruptible {
        inner: environment::wait_clock(environment),
        channel: &channel,
    };
    let admitted = admit(
        &source,
        &backend,
        &mut clock,
        &*monotonic,
        &mut lease,
        &request,
        with.wait,
    );
    // The admission is the first successful renewal cycle: its publication
    // sampled the lease clock last.
    let admitted_at = lease.sampled;
    let mut stage = admitted_stage(admitted, &channel, &with.claim.job, environment, &mut lease);
    let mut stop = None;
    if stage.cleanup && stage.status == 0 && channel.received().is_none() {
        match reverify(&source, &*monotonic, &mut lease, &request.claimant()) {
            Ok(Reverified::Owned(owned)) => {
                let io = Io {
                    source: &source,
                    backend: &backend,
                    monotonic: &*monotonic,
                };
                let reference = admitted_at.unwrap_or_else(|| monotonic.now());
                (stage.status, stop) = run_owned(
                    &owned, with, &channel, &io, &mut lease, &mut life, reference,
                );
            }
            Ok(Reverified::Lost(losses)) => {
                for loss in &losses {
                    say(&life.lost_line(&request.acquisition, loss));
                }
                stage.status = 125;
                stage.report_lost = false;
            }
            Err(error) => {
                say_all(&admit_failure(error, environment, &mut lease));
                say(&life.failed_line("verification"));
                stage.status = 125;
                stage.report_lost = false;
            }
        }
    }
    let mut status = stage.status;
    if stage.cleanup {
        let claimant = request.claimant();
        let released = release(&source, &backend, &*monotonic, &mut lease, &claimant);
        if let Some(failed) = cleaned(
            released,
            &stage,
            &life,
            &claimant.acquisition,
            stop.as_ref(),
            environment,
            &mut lease,
        ) {
            status = failed;
        }
    }
    if let Some(signal) = channel.received() {
        status = signal.status();
    }
    drop(channel);
    Decision {
        lines: Vec::new(),
        exit: status,
    }
}

/// Use the same per-call budget and clock for every wrapper snapshot read.
fn budgeted(store: &Store, monotonic: &Arc<dyn Clock>) -> Store {
    store
        .clone()
        .with_read_budget(GIT_BUDGET, Arc::clone(monotonic))
}

/// The store and the monotonic clock every renewal cycle uses.
struct Io<'a> {
    /// The store, with each read and hash under [`GIT_BUDGET`].
    source: &'a dyn Source,
    backend: &'a dyn Backend,
    monotonic: &'a dyn Clock,
}

/// Launch and supervise the command for `owned`, renewing every member under
/// `--renew` with the first cycle counting from `reference`: the status so
/// far (125 once renewal stopped the command), and why renewal stopped it.
fn run_owned(
    owned: &Owned,
    with: &parse::With,
    channel: &SignalChannel,
    io: &Io<'_>,
    lease: &mut WithLease<'_>,
    life: &mut Life,
    reference: Instant,
) -> (u8, Option<Halt>) {
    let environment = lease.environment;
    let mut renewing = with.renew.then(|| {
        Renewing::new(
            io.source,
            io.backend,
            io.monotonic,
            lease,
            owned.claimant(),
            with.claim.ttl,
            reference,
        )
    });
    let mut manual = Manual;
    let renewal: &mut dyn Renewal = match renewing.as_mut() {
        Some(renewing) => renewing,
        None => &mut manual,
    };
    let status = launch(
        owned,
        with,
        environment,
        channel,
        io.monotonic,
        life,
        renewal,
    );
    let stop = renewing.and_then(|renewing| renewing.stopped);
    // A command can hold the terminal with TOSTOP set. Report an operational
    // renewal failure only after supervision has stopped the command and
    // attempted to reclaim the terminal.
    if let Some(Halt::Failed(Some(diagnostic))) = &stop {
        say_all(diagnostic);
    }
    match stop {
        Some(stop) => (125, Some(stop)),
        None => (status, None),
    }
}

/// The admission request of `with` under the acquisition ID drawn once
/// before admission.
fn admission_request(with: &parse::With, acquisition: String) -> AdmissionRequest {
    AdmissionRequest {
        job: with.claim.job.clone(),
        holder: with.claim.holder.clone(),
        ttl: with.claim.ttl,
        parent: with.claim.parent.clone(),
        note: (!with.claim.note.is_empty()).then(|| with.claim.note.clone()),
        acquisition,
        paths: with.claim.paths.clone(),
        semaphores: with
            .semaphores
            .iter()
            .map(|(semaphore, count)| SemClaim {
                semaphore: semaphore.clone(),
                count: Some(*count),
            })
            .collect(),
    }
}

/// What admission decided.
struct Stage {
    /// Whether cleanup must run: something of this acquisition may be in
    /// the store.
    cleanup: bool,
    /// Whether cleanup reports the members it no longer owns.
    report_lost: bool,
    /// Whether a publication of unknown outcome ended admission, so a loss
    /// at cleanup means only that nothing of it was published.
    uncertain: bool,
    /// The status so far.
    status: u8,
}

/// Print what admission decided, as `cmd_with` does after `with_wait`.
fn admitted_stage(
    admitted: Result<Admitted, AdmitError>,
    channel: &SignalChannel,
    job: &str,
    environment: &Environment,
    lease: &mut WithLease<'_>,
) -> Stage {
    let stage = |cleanup, report_lost, uncertain, status| Stage {
        cleanup,
        report_lost,
        uncertain,
        status,
    };
    match (admitted, channel.received()) {
        (Ok(Admitted::Published { paths, slots, .. }), _) => {
            for grant in &slots {
                say(&acquired_line(grant));
            }
            if let Some(grant) = &paths {
                say(&claimed_line(grant));
            }
            stage(true, true, false, 0)
        }
        // A signal can end the wait, or arrive while a publication of unknown
        // outcome runs: clean up by identity, report nothing of admission.
        (_, Some(signal)) => stage(true, false, false, signal.status()),
        (Ok(Admitted::Refused(refused)), None) => {
            say_all(&refusal(job, &refused));
            stage(false, false, false, 1)
        }
        (Err(AdmitError::Write { detail, uncertain }), None) => {
            say_all(&Decision::error(Reason::StoreWrite, &detail));
            stage(uncertain, false, uncertain, 2)
        }
        (Err(error), None) => {
            let decision = admit_failure(error, environment, lease);
            say_all(&decision);
            stage(false, false, false, decision.exit)
        }
    }
}

/// Print what cleanup released and lost, as `with_cleanup` does: `Some`
/// status (125) when the acquisition lost a member, renewal stopped the
/// command, or cleanup failed. After renewal stopped it, the reports follow
/// the `released` lines: one `lost` line per member cleanup found lost (or,
/// when cleanup found none, per member renewal found lost), or `with-failed`
/// with reason `renewal`; a failed cleanup adds its own `with-failed`.
fn cleaned(
    released: Result<Released, AdmitError>,
    stage: &Stage,
    life: &Life,
    acquisition: &str,
    stop: Option<&Halt>,
    environment: &Environment,
    lease: &mut WithLease<'_>,
) -> Option<u8> {
    let renewal_failed = matches!(stop, Some(Halt::Failed(_)));
    let renewal_lost: &[Loss] = match stop {
        Some(Halt::Lost(losses)) => losses,
        _ => &[],
    };
    match released {
        Ok(released) => {
            if let Some(decision @ ReleaseDecision::Released { .. }) = &released.paths {
                say(&release_line(decision));
            }
            for slot in &released.slots {
                if let SemDecision::Released {
                    semaphore,
                    job,
                    live,
                    capacity,
                } = slot
                {
                    say(&format!(
                        "{{\"event\":\"released\",\"semaphore\":{},\"job\":{},\"live\":{live},\"capacity\":{capacity}}}",
                        json_string(semaphore),
                        json_string(job)
                    ));
                }
            }
            // After an uncertain publication, a loss means only that nothing
            // of this invocation was present to release.
            if stage.uncertain {
                return None;
            }
            let lost = if released.losses.is_empty() {
                renewal_lost
            } else {
                &released.losses
            };
            if stage.report_lost {
                for loss in lost {
                    say(&life.lost_line(acquisition, loss));
                }
            }
            if renewal_failed {
                say(&life.failed_line("renewal"));
            }
            (!lost.is_empty() || renewal_failed).then_some(125)
        }
        Err(error) => {
            for loss in renewal_lost {
                say(&life.lost_line(acquisition, loss));
            }
            if renewal_failed {
                say(&life.failed_line("renewal"));
            }
            say_all(&admit_failure(error, environment, lease));
            say(&life.failed_line("cleanup"));
            Some(125)
        }
    }
}

/// The job and the command's status, which the `lost` and `with-failed`
/// lines carry.
struct Life {
    job: String,
    /// The command's status; `None` until it ran (JSON null).
    command_status: Option<u8>,
}

impl Life {
    fn status(&self) -> String {
        self.command_status
            .map_or_else(|| "null".to_owned(), |status| status.to_string())
    }

    /// `with_lost_line`.
    fn lost_line(&self, acquisition: &str, loss: &Loss) -> String {
        format!(
            "{{\"event\":\"lost\",\"reason\":\"{}\",\"job\":{},\"acquisition\":{},\"command_status\":{}{}}}",
            loss.reason.as_str(),
            json_string(&self.job),
            json_string(acquisition),
            self.status(),
            loss.semaphore
                .as_deref()
                .map_or_else(String::new, |semaphore| format!(
                    ",\"semaphore\":{}",
                    json_string(semaphore)
                )),
        )
    }

    /// `with_failed`.
    fn failed_line(&self, reason: &str) -> String {
        format!(
            "{{\"event\":\"with-failed\",\"reason\":\"{reason}\",\"job\":{},\"command_status\":{}}}",
            json_string(&self.job),
            self.status()
        )
    }
}

/// Launch the command for an owned acquisition, which only reverification
/// hands out, and supervise it: the command's status, or 125 after a launch
/// failure. A signal pending now prevents the launch; the caller applies its
/// status. A signal that arrives during the launch cancels it in the same
/// way (the gate in [`crate::unix`]); the command then never runs.
fn launch(
    _owned: &Owned,
    with: &parse::With,
    environment: &Environment,
    channel: &SignalChannel,
    monotonic: &dyn Clock,
    life: &mut Life,
    renewal: &mut dyn Renewal,
) -> u8 {
    if channel.received().is_some() {
        return 0;
    }
    let Some((program, arguments)) = with.command.split_first() else {
        say(&life.failed_line("launch"));
        return 125;
    };
    // The controlling terminal, whoever holds it now: the launch hands it
    // over only from the wrapper's group, and a wrapper continued in the
    // foreground later hands it over then.
    let terminal = Terminal::controlling();
    let gate = launch_gate(environment);
    // A bare name is resolved through PATH here, as a shell resolves it, so
    // the `sh` fallback and the 127/126 decision see the file PATH named.
    let resolved = on_path(program, std::env::var_os("PATH").as_deref());
    let target = resolved.as_deref().unwrap_or_else(|| Path::new(program));
    let spawned = Group::spawn(
        Command::new(target).arg0(program).args(arguments),
        terminal.as_ref(),
        channel,
        gate.as_ref(),
    )
    .or_else(|error| match error {
        // As `execvp` and a shell do, a file the kernel cannot execute
        // because it has no `#!` line runs as a `sh` script. The failed
        // attempt has already given the terminal back.
        SpawnError::Exec(error) if error.raw_os_error() == Some(libc::ENOEXEC) => Group::spawn(
            Command::new("/bin/sh").arg(target).args(arguments),
            terminal.as_ref(),
            channel,
            None,
        ),
        error => Err(error),
    });
    let (child, group) = match spawned {
        Ok(spawned) => spawned,
        // The caller applies the signal's status; nothing ran.
        Err(SpawnError::Cancelled) => return 0,
        Err(SpawnError::Gate(_)) => {
            say(&life.failed_line("launch"));
            return 125;
        }
        Err(SpawnError::Exec(error)) => {
            // As the reference's command shell reports a command it cannot
            // run: a diagnostic, and 127 (not found) or 126 (found but not
            // executable) as the command's status. A failure to create the
            // process at all is a launch failure.
            let shown = program.to_string_lossy();
            let explicit_path = program.as_bytes().contains(&b'/');
            let (status, detail): (u8, Cow<'_, str>) = match error.raw_os_error() {
                Some(libc::EAGAIN | libc::ENOMEM) | None => {
                    say(&format!("git-locks: {shown}: {error}"));
                    say(&life.failed_line("launch"));
                    return 125;
                }
                Some(libc::ENOENT) => {
                    let detail = if resolved.is_some() || (explicit_path && target.exists()) {
                        "No such file or directory"
                    } else {
                        "command not found"
                    };
                    (127, detail.into())
                }
                Some(libc::EACCES) if explicit_path && target.is_dir() => {
                    (126, "Is a directory".into())
                }
                Some(libc::EISDIR) => (126, "Is a directory".into()),
                Some(libc::EACCES | libc::EPERM) => (126, "Permission denied".into()),
                Some(libc::ENOTDIR) => (126, "Not a directory".into()),
                Some(libc::ELOOP) => (126, "Too many levels of symbolic links".into()),
                Some(_) => (126, error.to_string().into()),
            };
            say(&format!("git-locks: {shown}: {detail}"));
            life.command_status = Some(status);
            return status;
        }
    };
    let mut launched = Launched {
        child,
        group,
        channel,
        terminal,
    };
    match supervise(&mut launched, monotonic, renewal) {
        Ok(ended) => {
            let status = u8::try_from(ended.status).unwrap_or(u8::MAX);
            life.command_status = Some(status);
            status
        }
        Err(failed) => {
            // The command launched: its status, once reaped, is reported.
            life.command_status = failed
                .status
                .map(|status| u8::try_from(status).unwrap_or(u8::MAX));
            say(&format!(
                "git-locks: cannot supervise the command: {}",
                failed.error
            ));
            say(&life.failed_line("launch"));
            125
        }
    }
}

/// A spawned child, its process group and the signal channel.
struct Launched<'c> {
    child: Child,
    group: Group,
    channel: &'c SignalChannel,
    /// The controlling terminal, if there is one.
    terminal: Option<Terminal>,
}

/// The test hooks' launch gate: with `GIT_LOCKS_TEST_HOOKS=1` and
/// `GIT_LOCKS_PAUSE_IN_LAUNCH=<fifo>`, the launching child writes `closed`
/// to `<fifo>.ready` after its handoff step (whether or not it took the
/// terminal), then waits for a `g` byte
/// on `<fifo>`; any other byte or end of file fails the launch, and INT or
/// TERM cancels it. Both FIFOs are opened here, before the fork; the open
/// of `<fifo>` waits for the test's writer.
fn launch_gate(environment: &Environment) -> Option<LaunchGate> {
    if environment
        .get("GIT_LOCKS_TEST_HOOKS")
        .is_none_or(|value| value != "1")
    {
        return None;
    }
    let gate = environment
        .get("GIT_LOCKS_PAUSE_IN_LAUNCH")
        .filter(|gate| !gate.is_empty())?;
    let gate = PathBuf::from(gate);
    let mut ready = gate.clone().into_os_string();
    ready.push(".ready");
    Some(LaunchGate {
        ready: std::fs::OpenOptions::new().write(true).open(ready).ok()?,
        gate: std::fs::File::open(&gate).ok()?,
    })
}

/// The first executable file named `program` in a `PATH` directory, as a
/// shell's command search finds it. An empty entry is the working directory
/// and an unset PATH uses the system utility path. A name with `/` is used
/// as given, so it returns `None` here.
fn on_path(program: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    if program.is_empty() || program.as_bytes().contains(&b'/') {
        return None;
    }
    let default_path;
    let path = if let Some(path) = path {
        path
    } else {
        default_path = unix::default_search_path()?;
        &default_path
    };
    std::env::split_paths(path).find_map(|directory| {
        let directory = if directory.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            directory
        };
        let candidate = directory.join(program);
        (candidate.is_file() && unix::can_execute(&candidate)).then_some(candidate)
    })
}

#[test]
fn unset_path_resolves_a_bare_command_through_the_default_search_path() {
    let shell = on_path(OsStr::new("sh"), None).expect("find sh on the system search path");
    assert!(shell.is_absolute(), "{shell:?}");
    assert_eq!(shell.file_name(), Some(OsStr::new("sh")));
}

/// A shell's status for an exit status: the code, or 128 plus the signal.
fn shell_status(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt as _;
    status
        .code()
        .or_else(|| status.signal().map(|signal| signal.saturating_add(128)))
        .unwrap_or(125)
}

impl Supervised for Launched<'_> {
    fn try_exit(&mut self) -> io::Result<Option<i32>> {
        Ok(self.child.try_wait()?.map(shell_status))
    }

    fn wait_exit(&mut self) -> io::Result<i32> {
        Ok(shell_status(self.child.wait()?))
    }

    fn signal_group(&mut self, signal: GroupSignal) -> io::Result<bool> {
        self.group.signal(signal)
    }

    fn wait_event(&mut self, timeout: Option<Duration>) -> io::Result<Vec<Signal>> {
        self.channel.wait(timeout)
    }

    fn stopped(&mut self) -> io::Result<Option<Stop>> {
        self.group.stopped()
    }

    fn take_stop_request(&mut self) -> bool {
        self.channel.take_stop_request()
    }

    fn suspend(&mut self) -> io::Result<()> {
        unix::stop_self()
    }

    fn owns_terminal(&mut self) -> bool {
        self.terminal.as_ref().is_some_and(Terminal::owned)
    }

    fn hand_terminal(&mut self) -> bool {
        self.terminal
            .as_ref()
            .is_some_and(|terminal| self.group.hand(terminal).is_ok())
    }

    fn reclaim_terminal(&mut self) {
        if let Some(terminal) = &self.terminal {
            let _ = self.group.reclaim(terminal);
        }
    }
}

/// The waiting clock, ended by a pending INT or TERM between passes, as
/// `pause_then_sample` ends the wait when `W_SIGNAL` is set.
struct Interruptible<'c> {
    inner: Box<dyn WaitClock>,
    channel: &'c SignalChannel,
}

impl Interruptible<'_> {
    fn interrupted(&self) -> Result<(), ClockFault> {
        if self.channel.received().is_some() {
            Err(ClockFault::Unreadable("interrupted".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl WaitClock for Interruptible<'_> {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        self.inner.sample()
    }

    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault> {
        self.interrupted()?;
        self.inner.pause(from, target)?;
        self.interrupted()
    }
}

/// Why renewal stopped the command.
enum Halt {
    /// A cycle found these members not owned live.
    Lost(Vec<Loss>),
    /// A cycle failed operationally: a Git call, the lease clock, 200 lost
    /// root comparisons, or the cycle deadline.
    Failed(Option<Decision>),
}

/// The opt-in renewal of `with --renew` (git-stunts/locks#78), as
/// `docs/decisions/reservation-lifecycle.md` schedules it: a cycle falls due
/// `TTL / 3` seconds of monotonic time after the reference instant, the
/// instant the last successful cycle (the admission first) sampled its lease
/// time, and must publish within `TTL - 1` seconds of it. The supervisor's
/// loop runs every cycle, so none outlives the wrapper.
struct Renewing<'r, 'e> {
    source: &'r dyn Source,
    backend: &'r dyn Backend,
    monotonic: &'r dyn Clock,
    lease: &'r mut WithLease<'e>,
    claimant: &'r Claimant,
    ttl: u64,
    /// `TTL / 3`.
    interval: Duration,
    /// `TTL - 1`: the cycle deadline after the reference instant.
    span: Duration,
    reference: Instant,
    pace: Pace,
    /// The due reading last announced to a test clock.
    announced: Option<u64>,
    /// Why renewal stopped, once it has.
    stopped: Option<Halt>,
}

impl<'r, 'e> Renewing<'r, 'e> {
    /// The renewal of `claimant`'s members for `ttl` seconds, the first
    /// cycle counting from `reference`.
    fn new(
        source: &'r dyn Source,
        backend: &'r dyn Backend,
        monotonic: &'r dyn Clock,
        lease: &'r mut WithLease<'e>,
        claimant: &'r Claimant,
        ttl: u64,
        reference: Instant,
    ) -> Self {
        let pace = environment::pace(lease.environment);
        Self {
            source,
            backend,
            monotonic,
            lease,
            claimant,
            ttl,
            interval: Duration::from_secs(ttl / 3),
            span: Duration::from_secs(ttl.saturating_sub(1)),
            reference,
            pace,
            announced: None,
            stopped: None,
        }
    }

    fn next(&self) -> Instant {
        self.reference
            .checked_add(self.interval)
            .unwrap_or(self.reference)
    }
}

impl Renewal for Renewing<'_, '_> {
    fn due(&mut self, now: Instant) -> bool {
        self.stopped.is_none() && now >= self.next()
    }

    fn wake(&mut self, now: Instant) -> Option<Duration> {
        if self.stopped.is_some() {
            return None;
        }
        let next = self.next();
        let remaining = next.saturating_duration_since(now);
        // Under the test clock, each new due reading is announced once: after
        // each cycle, and after a step of the clock moves it.
        if let Some(target) = self.pace.target(self.monotonic, next)
            && self.announced != Some(target)
        {
            self.announced = Some(target);
            self.pace.announce(target);
        }
        Some(self.pace.wait(remaining))
    }

    fn renew(&mut self) -> bool {
        let deadline = self
            .reference
            .checked_add(self.span)
            .unwrap_or(self.reference);
        let cycle = git_locks_core::renew(
            self.source,
            self.backend,
            self.monotonic,
            &mut *self.lease,
            self.claimant,
            self.ttl,
            deadline,
        );
        self.stopped = match cycle {
            Ok(Renewed::Renewed { .. }) => {
                // The next cycle counts from this one's lease-time sample.
                if let Some(sampled) = self.lease.sampled {
                    self.reference = sampled;
                }
                return true;
            }
            Ok(Renewed::Lost(losses)) => Some(Halt::Lost(losses)),
            Ok(Renewed::Late) => Some(Halt::Failed(None)),
            Err(error) => {
                let environment = self.lease.environment;
                Some(Halt::Failed(Some(admit_failure(
                    error,
                    environment,
                    self.lease,
                ))))
            }
        };
        false
    }
}

/// The lease clock, generation tokens and test gates of one `with`.
struct WithLease<'e> {
    environment: &'e Environment,
    random: SplitMix64,
    /// The decision of the last lease clock failure.
    fault: Option<Decision>,
    /// The monotonic clock, read as each attempt samples the lease clock.
    monotonic: Arc<dyn Clock>,
    /// The monotonic reading of the last lease-clock sample.
    sampled: Option<Instant>,
}

impl Lease for WithLease<'_> {
    fn now(&mut self) -> Result<u64, String> {
        self.sampled = Some(self.monotonic.now());
        self.publication_now()
    }

    fn publication_now(&mut self) -> Result<u64, String> {
        environment::lease_clock(self.environment).map_err(|decision| {
            self.fault = Some(decision);
            "the lease clock failed".to_owned()
        })
    }

    fn generation(&mut self, now: u64) -> String {
        let first = self.random.next_u64() % 32_768;
        let second = self.random.next_u64() % 32_768;
        format!("{now} {} {first}{second}", std::process::id())
    }

    fn gate(&mut self, gate: Gate) {
        let name = match gate {
            Gate::AfterRead => "GIT_LOCKS_PAUSE_AFTER_READ",
            Gate::BeforeCommit => "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
        };
        test_gate(self.environment, name);
    }
}

fn clock_failure() -> Decision {
    Decision::error(Reason::Clock, "the lease clock failed")
}

/// The lines of a refused admission, exit 1.
fn refusal(job: &str, outcome: &Refused) -> Decision {
    let lines = match outcome {
        Refused::Admission(AdmissionRefusal::Active { semaphore }) => vec![format!(
            "{{\"event\":\"refused\",\"reason\":\"active\",\"job\":{}{}}}",
            json_string(job),
            semaphore
                .as_deref()
                .map_or_else(String::new, |semaphore| format!(
                    ",\"semaphore\":{}",
                    json_string(semaphore)
                ))
        )],
        Refused::Admission(AdmissionRefusal::Paths(refusals)) => {
            refusals.iter().map(refusal_line).collect()
        }
        Refused::Admission(AdmissionRefusal::Semaphore(refusal)) => refused(refusal)
            .lines
            .into_iter()
            .map(|(_, line)| line)
            .collect(),
        Refused::Transaction(detail) => vec![format!(
            "{{\"event\":\"refused\",\"reason\":\"transaction\",\"detail\":{}}}",
            json_string(detail)
        )],
    };
    Decision {
        lines: lines
            .into_iter()
            .map(|line| (crate::decision::Stream::Stderr, line))
            .collect(),
        exit: 1,
    }
}

/// The error line of an admission, reverification or release failure.
fn admit_failure(
    error: AdmitError,
    environment: &Environment,
    lease: &mut WithLease<'_>,
) -> Decision {
    match error {
        AdmitError::Read(error) => Decision::error(Reason::StoreRead, &error.to_string()),
        AdmitError::Write { detail, .. } => Decision::error(Reason::StoreWrite, &detail),
        AdmitError::Plan(error) => Decision::error(Reason::Failed, &error.to_string()),
        AdmitError::Lease(_) => lease.fault.take().unwrap_or_else(clock_failure),
        AdmitError::Clock(ClockFault::Backwards) => {
            let which = if environment.get("GIT_LOCKS_CLOCK").is_some() {
                "test"
            } else {
                "system"
            };
            Decision::error(
                Reason::Clock,
                &format!("{which} clock moved backwards while waiting"),
            )
        }
        AdmitError::Clock(ClockFault::Unreadable(detail)) => {
            Decision::error(Reason::Clock, &detail)
        }
        AdmitError::Clock(ClockFault::Range(at)) => {
            Decision::error(Reason::Usage, &past_range("--wait", "deadline", at))
        }
        AdmitError::Transaction(detail) => Decision {
            lines: vec![(
                crate::decision::Stream::Stderr,
                format!(
                    "{{\"event\":\"refused\",\"reason\":\"transaction\",\"detail\":{}}}",
                    json_string(&detail)
                ),
            )],
            exit: 1,
        },
        AdmitError::Stopped => {
            Decision::error(Reason::Failed, "the admission deadline stopped a replan")
        }
    }
}
