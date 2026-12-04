//! `with` without a terminal (git-stunts/locks#265): admission, launch,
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
//! runs in a process group of its own ([`crate::supervise`]); cleanup then
//! releases every member the acquisition still holds, and reports each that
//! it no longer owns as `lost`.
//!
//! Lines go to stderr as each step decides them; the command keeps its own
//! stdin, stdout and stderr. The exit statuses are those of
//! `docs/wrapper-lifetime.md`.

use std::ffi::OsStr;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

use git_locks_core::{
    AdmissionRefusal, AdmissionRequest, AdmitError, Admitted, Clock, ClockFault, GIT_BUDGET, Gate,
    GitCli, Lease, Loss, Owned, Random, Refused, ReleaseDecision, Released, Reverified, SemClaim,
    SemDecision, SplitMix64, Store, WaitClock, admit, release, reverify,
};

use crate::claim::{Traced, claimed_line, new_acquisition, refusal_line, test_gate};
use crate::decision::{Decision, Reason};
use crate::environment::{self, Environment};
use crate::grammar::past_range;
use crate::lifecycle::release_line;
use crate::parse;
use crate::sem::{acquired_line, refused};
use crate::supervise::{Supervised, supervise};
use crate::text::json_string;
use crate::unix::{self, Group, GroupSignal, Signal, SignalChannel};

/// The refusal of a terminal-attached invocation, before admission.
pub(crate) fn terminal_refusal() -> Decision {
    Decision::error(
        Reason::Usage,
        "with: a command attached to the terminal's foreground is not available in this preview \
         (git-stunts/locks#266); run it without a foreground terminal (in the background, or under setsid), or use bin/git-locks",
    )
}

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
    let channel = match SignalChannel::install() {
        Ok(channel) => channel,
        Err(error) => {
            return Decision::error(
                Reason::StoreWrite,
                &format!("cannot prepare the wrapper's signal channel: {error}"),
            );
        }
    };
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let source = Traced::new(&store, environment);
    let monotonic = environment::monotonic(environment);
    let backend = GitCli::new(&store)
        .with_clock(Arc::clone(&monotonic))
        .with_budget(GIT_BUDGET);
    let mut lease = WithLease {
        environment,
        random: SplitMix64::from_entropy(),
        fault: None,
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
    let mut stage = admitted_stage(admitted, &channel, &with.claim.job, environment, &mut lease);
    if stage.cleanup && stage.status == 0 && channel.received().is_none() {
        match reverify(&source, &*monotonic, &mut lease, &request.claimant()) {
            Ok(Reverified::Owned(owned)) => {
                stage.status = launch(&owned, with, &channel, &*monotonic, &mut life);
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
/// status (125) when the acquisition lost a member or cleanup failed.
fn cleaned(
    released: Result<Released, AdmitError>,
    stage: &Stage,
    life: &Life,
    acquisition: &str,
    environment: &Environment,
    lease: &mut WithLease<'_>,
) -> Option<u8> {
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
            if released.losses.is_empty() || stage.uncertain {
                return None;
            }
            if stage.report_lost {
                for loss in &released.losses {
                    say(&life.lost_line(acquisition, loss));
                }
            }
            Some(125)
        }
        Err(error) => {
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
/// status.
fn launch(
    _owned: &Owned,
    with: &parse::With,
    channel: &SignalChannel,
    monotonic: &dyn Clock,
    life: &mut Life,
) -> u8 {
    if channel.received().is_some() {
        return 0;
    }
    let Some((program, arguments)) = with.command.split_first() else {
        say(&life.failed_line("launch"));
        return 125;
    };
    // A bare name is resolved through PATH here, as a shell resolves it, so
    // the `sh` fallback and the 127/126 decision see the file PATH named.
    let resolved = on_path(program);
    let target = resolved.as_deref().unwrap_or_else(|| Path::new(program));
    let spawned =
        Group::spawn(Command::new(target).arg0(program).args(arguments)).or_else(|error| {
            // As `execvp` and a shell do, a file the kernel cannot execute
            // because it has no `#!` line runs as a `sh` script.
            if error.raw_os_error() == Some(libc::ENOEXEC) {
                Group::spawn(Command::new("/bin/sh").arg(target).args(arguments))
            } else {
                Err(error)
            }
        });
    let (child, group) = match spawned {
        Ok(spawned) => spawned,
        Err(error) => {
            // As the reference's command shell reports a command it cannot
            // run: a diagnostic, and 127 (not found) or 126 (found but not
            // executable) as the command's status. A failure to create the
            // process at all is a launch failure.
            let shown = program.to_string_lossy();
            let found = resolved.is_some()
                || (program.as_bytes().contains(&b'/') && Path::new(program).exists());
            let status = match error.raw_os_error() {
                Some(libc::EAGAIN | libc::ENOMEM) | None => {
                    say(&format!("git-locks: {shown}: {error}"));
                    say(&life.failed_line("launch"));
                    return 125;
                }
                Some(libc::ENOENT) if !found => {
                    say(&format!("git-locks: {shown}: command not found"));
                    127
                }
                Some(_) => {
                    say(&format!("git-locks: {shown}: {error}"));
                    126
                }
            };
            life.command_status = Some(status);
            return status;
        }
    };
    let mut launched = Launched {
        child,
        group,
        channel,
    };
    match supervise(&mut launched, monotonic) {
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
}

/// The first executable file named `program` in a `PATH` directory, as a
/// shell's command search finds it (an empty entry is the working
/// directory); `None` for a name with a `/`, which is used as given, or for
/// a name no directory holds.
fn on_path(program: &OsStr) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    if program.is_empty() || program.as_bytes().contains(&b'/') {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|directory| {
        let directory = if directory.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            directory
        };
        let candidate = directory.join(program);
        std::fs::metadata(&candidate)
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .then_some(candidate)
    })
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

    fn stopped(&mut self) -> io::Result<bool> {
        self.group.stopped()
    }

    fn suspend(&mut self) -> io::Result<()> {
        unix::stop_self()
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

/// The lease clock, generation tokens and test gates of one `with`.
struct WithLease<'e> {
    environment: &'e Environment,
    random: SplitMix64,
    /// The decision of the last lease clock failure.
    fault: Option<Decision>,
}

impl Lease for WithLease<'_> {
    fn now(&mut self) -> Result<u64, String> {
        environment::clocks(self.environment)
            .map(|clocks| clocks.lease)
            .map_err(|decision| {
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
