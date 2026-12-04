//! The preview's one Unix boundary (git-stunts/locks#265): every `unsafe`
//! call of the crate, behind narrow operations that enforce their own safety
//! requirements. Nothing else in the crate may use `unsafe`; the workspace
//! lint denies it, and this module carries the only exception.
//!
//! It offers three things to the `with` supervisor, which stays in safe Rust:
//!
//! - [`SignalChannel`]: INT, TERM and CHLD handlers that record the signal in
//!   an atomic and write its number to a non-blocking self-pipe, and a
//!   [`SignalChannel::wait`] that sleeps in `poll` until a signal or a
//!   timeout. Installing it unblocks those signals; dropping it restores the
//!   caller's dispositions and mask. An INT or TERM the caller ignored stays
//!   ignored, so the command inherits that ignore, as under the Bash wrapper.
//! - [`Group`]: the process group of a child that [`Group::spawn`] starts
//!   with `Command::process_group(0)`; [`Group::signal`] sends
//!   `kill(-pgid, …)` only to such a group, never to group 0, 1 or the
//!   wrapper's own. [`Group::stopped`] reports and consumes a stop of the
//!   child, and [`stop_self`] stops the wrapper until it is continued.
//! - [`foreground_terminal`]: whether stdin, stdout, stderr or the
//!   controlling terminal (`/dev/tty`) is a terminal whose foreground process
//!   group is the wrapper's (`tcgetpgrp`, `getpgrp`), read directly, never
//!   through `ps`.
//!
//! Nothing here forks or executes by itself: the child is spawned by
//! `std::process::Command`, which empties the signal mask and resets
//! `SIGPIPE` in the child, and `exec` resets every handler this module
//! installs to its default.
//!
//! git-stunts/locks#266 extends this module with the terminal handoff; its
//! gate must not wait in `pre_exec` for the parent, because `spawn()` waits
//! for the child's `exec` attempt before it returns.

#![allow(unsafe_code)]

use std::fs::File;
use std::io::{self, IsTerminal as _, Read as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

/// The write end of the installed channel's pipe, or -1.
static WRITE_END: AtomicI32 = AtomicI32::new(-1);
/// The last INT or TERM the handler received since the channel was
/// installed, or 0.
static RECEIVED: AtomicI32 = AtomicI32::new(0);
/// Whether a channel is installed; at most one per process.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// A signal the wrapper forwards and exits by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    /// SIGINT: exit 130.
    Interrupt,
    /// SIGTERM: exit 143.
    Terminate,
}

impl Signal {
    /// The wrapper's exit status for this signal.
    pub(crate) const fn status(self) -> u8 {
        match self {
            Self::Interrupt => 130,
            Self::Terminate => 143,
        }
    }

    const fn number(self) -> libc::c_int {
        match self {
            Self::Interrupt => libc::SIGINT,
            Self::Terminate => libc::SIGTERM,
        }
    }

    const fn from_number(number: libc::c_int) -> Option<Self> {
        match number {
            libc::SIGINT => Some(Self::Interrupt),
            libc::SIGTERM => Some(Self::Terminate),
            _ => None,
        }
    }
}

/// What [`Group::signal`] sends to a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupSignal {
    /// A forwarded INT or TERM.
    Forward(Signal),
    /// SIGCONT, so a stopped member can act on a pending signal.
    Continue,
    /// SIGKILL.
    Kill,
    /// Signal 0: only whether a member remains.
    Probe,
}

impl GroupSignal {
    const fn number(self) -> libc::c_int {
        match self {
            Self::Forward(signal) => signal.number(),
            Self::Continue => libc::SIGCONT,
            Self::Kill => libc::SIGKILL,
            Self::Probe => 0,
        }
    }
}

/// `errno` of the calling thread.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: `__errno_location` has no preconditions and returns the calling
    // thread's errno slot, valid for the thread's lifetime.
    unsafe { libc::__errno_location() }
}

/// `errno` of the calling thread.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
fn errno_location() -> *mut libc::c_int {
    // SAFETY: `__error` has no preconditions and returns the calling thread's
    // errno slot, valid for the thread's lifetime.
    unsafe { libc::__error() }
}

/// The signal handler. Async-signal-safe: it touches only atomics, `errno`
/// (saved and restored) and `write(2)` on a non-blocking pipe; a full pipe
/// drops the byte, and the atomic still records INT or TERM.
extern "C" fn record(number: libc::c_int) {
    let errno = errno_location();
    // SAFETY: `errno` points at this thread's errno slot (see
    // `errno_location`); reading and restoring it is async-signal-safe.
    let saved = unsafe { errno.read() };
    if Signal::from_number(number).is_some() {
        RECEIVED.store(number, Ordering::SeqCst);
    }
    let fd = WRITE_END.load(Ordering::SeqCst);
    if fd >= 0 {
        // Every handled signal number fits in a byte.
        let byte = u8::try_from(number).unwrap_or(0);
        // SAFETY: `fd` is the open, non-blocking write end of the channel's
        // pipe (it is set to -1 before the pipe closes), and the buffer is
        // one valid byte on this stack frame. `write` is async-signal-safe.
        let _ = unsafe { libc::write(fd, (&raw const byte).cast::<libc::c_void>(), 1) };
    }
    // SAFETY: as above.
    unsafe { errno.write(saved) };
}

/// Mark `fd` non-blocking and close-on-exec.
fn configure(fd: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` with F_GETFL/F_SETFL/F_GETFD/F_SETFD takes and returns
    // plain integers; an invalid `fd` is reported as EBADF, never UB.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The signals the channel handles.
const HANDLED: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGCHLD];

/// `number`'s current disposition.
fn current(number: libc::c_int) -> io::Result<libc::sigaction> {
    // SAFETY: a zeroed `sigaction` is a valid value of the C struct for
    // `sigaction` to overwrite; a null new action only queries; `number` is
    // one of `HANDLED`.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(number, std::ptr::null(), &raw mut old) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(old)
    }
}

/// Set `number`'s disposition to the `record` handler.
fn handle(number: libc::c_int) -> io::Result<()> {
    // SAFETY: a zeroed `sigaction` is a valid value of the C struct; the mask
    // is then initialized with `sigemptyset`. The handler is `record`, an
    // `extern "C" fn(c_int)` that is async-signal-safe, and `number` is one
    // of `HANDLED`, all catchable.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = record as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&raw mut action.sa_mask);
        if libc::sigaction(number, &raw const action, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Restore a disposition `current` returned.
fn restore(number: libc::c_int, saved: &libc::sigaction) {
    // SAFETY: `saved` is a disposition the kernel returned for `number`.
    let _ = unsafe { libc::sigaction(number, saved, std::ptr::null_mut()) };
}

/// Unblock `HANDLED` in the calling thread; the mask before.
fn unblock() -> io::Result<libc::sigset_t> {
    // SAFETY: both sets are zeroed values of the C type, initialized by
    // `sigemptyset`/`sigaddset` or filled by `pthread_sigmask` before use;
    // every number is a valid signal.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        for number in HANDLED {
            libc::sigaddset(&raw mut set, number);
        }
        let error = libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, &raw mut old);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        Ok(old)
    }
}

/// The installed INT, TERM and CHLD handlers and the read end of their pipe.
/// Dropping it restores every disposition it changed and the signal mask
/// before the pipe closes.
pub(crate) struct SignalChannel {
    read: File,
    write_end: OwnedFd,
    /// The caller's disposition of each signal this channel handles.
    saved: Vec<(libc::c_int, libc::sigaction)>,
    /// The caller's signal mask, once unblocked.
    mask: Option<libc::sigset_t>,
}

impl SignalChannel {
    /// Install the handlers. Only one channel exists per process. An INT or
    /// TERM the caller ignores stays ignored.
    ///
    /// # Errors
    ///
    /// The pipe, a handler or the mask could not be set up, or a channel is
    /// installed.
    pub(crate) fn install() -> io::Result<Self> {
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return Err(io::Error::other("a signal channel is already installed"));
        }
        let mut fds = [-1 as libc::c_int; 2];
        // SAFETY: `fds` is a valid two-element array for `pipe` to fill.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
            INSTALLED.store(false, Ordering::SeqCst);
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `pipe` succeeded, so both descriptors are open and owned by
        // nothing else; each is wrapped exactly once.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
        // From here on, `Drop` undoes whatever has been set up.
        let mut channel = Self {
            read: File::from(read),
            write_end: write,
            saved: Vec::new(),
            mask: None,
        };
        configure(channel.read.as_raw_fd())?;
        configure(channel.write_end.as_raw_fd())?;
        RECEIVED.store(0, Ordering::SeqCst);
        WRITE_END.store(channel.write_end.as_raw_fd(), Ordering::SeqCst);
        for number in HANDLED {
            let old = current(number)?;
            if number != libc::SIGCHLD && old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            handle(number)?;
            channel.saved.push((number, old));
        }
        channel.mask = Some(unblock()?);
        Ok(channel)
    }

    /// The last INT or TERM received since the channel was installed.
    #[expect(
        clippy::unused_self,
        reason = "only an installed channel records signals, so asking needs one"
    )]
    pub(crate) fn received(&self) -> Option<Signal> {
        Signal::from_number(RECEIVED.load(Ordering::SeqCst))
    }

    /// Sleep until a handled signal arrives or `timeout` passes (`None`: no
    /// timeout), then return every INT and TERM read from the pipe, in order.
    /// A CHLD only wakes the caller.
    ///
    /// # Errors
    ///
    /// `poll` or the pipe read failed.
    pub(crate) fn wait(&self, timeout: Option<Duration>) -> io::Result<Vec<Signal>> {
        let millis = timeout.map_or(-1, |timeout| {
            libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX)
        });
        let mut descriptor = libc::pollfd {
            fd: self.read.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `descriptor` is one valid `pollfd` for the duration of the
        // call, and the count is 1.
        let ready = unsafe { libc::poll(&raw mut descriptor, 1, millis) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(Vec::new())
            } else {
                Err(error)
            };
        }
        let mut signals = Vec::new();
        let mut buffer = [0_u8; 64];
        loop {
            match (&self.read).read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => signals.extend(
                    buffer
                        .iter()
                        .take(count)
                        .filter_map(|byte| Signal::from_number(libc::c_int::from(*byte))),
                ),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(signals)
    }
}

impl Drop for SignalChannel {
    fn drop(&mut self) {
        for (number, saved) in self.saved.iter().rev() {
            restore(*number, saved);
        }
        if let Some(mask) = &self.mask {
            // SAFETY: `mask` is the set `pthread_sigmask` returned.
            let _ = unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, mask, std::ptr::null_mut()) };
        }
        WRITE_END.store(-1, Ordering::SeqCst);
        INSTALLED.store(false, Ordering::SeqCst);
    }
}

/// Whether an installed channel has received INT or TERM: false while no
/// channel is installed, as for every command but `with`.
pub(crate) fn interrupted() -> bool {
    INSTALLED.load(Ordering::SeqCst) && RECEIVED.load(Ordering::SeqCst) != 0
}

/// The wrapper's own process group.
fn own_group() -> libc::pid_t {
    // SAFETY: `getpgrp` has no preconditions and cannot fail.
    unsafe { libc::getpgrp() }
}

/// The process group a child leads because [`Group::spawn`] started it with
/// `process_group(0)`. Its ID is never 0, 1 or the wrapper's own group, so
/// [`Group::signal`] cannot reach the wrapper or every process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group(libc::pid_t);

impl Group {
    /// Spawn `command` as the leader of a new process group.
    ///
    /// # Errors
    ///
    /// The spawn failed, or the child cannot name a group other than the
    /// wrapper's; the child is then killed and reaped.
    pub(crate) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let mut child = command.process_group(0).spawn()?;
        let group = libc::pid_t::try_from(child.id())
            .ok()
            .filter(|id| *id > 1 && *id != own_group());
        if let Some(id) = group {
            return Ok((child, Self(id)));
        }
        let _ = child.kill();
        let _ = child.wait();
        Err(io::Error::other(
            "the command cannot lead a separate process group",
        ))
    }

    /// Send `signal` to every member: `Ok(false)` when the group has no
    /// member left (`ESRCH`). A member the wrapper may not signal (`EPERM`,
    /// such as a setuid program) counts as present and is otherwise ignored,
    /// as the reference ignores `kill` failures.
    ///
    /// # Errors
    ///
    /// `kill` failed for another reason.
    pub(crate) fn signal(self, signal: GroupSignal) -> io::Result<bool> {
        let Some(target) = self.0.checked_neg() else {
            return Err(io::Error::other("process group out of range"));
        };
        // SAFETY: `target` is the negation of a group ID greater than 1 that is
        // not the wrapper's (enforced by `Group::spawn`), so `kill` addresses
        // only that group; the signal number is a valid constant or 0.
        if unsafe { libc::kill(target, signal.number()) } == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(false),
            Some(libc::EPERM) => Ok(true),
            _ => Err(error),
        }
    }

    /// Whether the group's leader, the spawned child, has stopped since the
    /// last call; the stop is consumed. Its exit is left for `Child`.
    ///
    /// # Errors
    ///
    /// `waitid` failed for another reason than the child being gone.
    pub(crate) fn stopped(self) -> io::Result<bool> {
        let Ok(id) = libc::id_t::try_from(self.0) else {
            return Ok(false);
        };
        // SAFETY: a zeroed `siginfo_t` is a valid value for `waitid` to fill;
        // `WSTOPPED | WNOHANG` without `WEXITED` neither blocks nor reaps.
        // `si_pid` reads the field `waitid` sets (0 when nothing changed).
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            if libc::waitid(
                libc::P_PID,
                id,
                &raw mut info,
                libc::WSTOPPED | libc::WNOHANG,
            ) != 0
            {
                let error = io::Error::last_os_error();
                return if error.raw_os_error() == Some(libc::ECHILD) {
                    Ok(false)
                } else {
                    Err(error)
                };
            }
            Ok(info.si_pid() != 0)
        }
    }
}

/// Stop the wrapper as a job-control stop does, until it is continued.
///
/// # Errors
///
/// `kill` failed.
pub(crate) fn stop_self() -> io::Result<()> {
    // SAFETY: `getpid` cannot fail; SIGSTOP to the calling process only
    // suspends it, and the call returns once it is continued.
    if unsafe { libc::kill(libc::getpid(), libc::SIGSTOP) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Whether stdin, stdout, stderr or the controlling terminal is a terminal
/// whose foreground process group is the wrapper's own: the
/// terminal-attached execution that git-stunts/locks#266 supports and this
/// preview refuses.
pub(crate) fn foreground_terminal() -> bool {
    let ours = own_group();
    let attached = |fd: RawFd| {
        // SAFETY: `tcgetpgrp` only reads the terminal's foreground group; a
        // descriptor that is closed or not this process's controlling
        // terminal is reported as an error (-1), never UB.
        let foreground = unsafe { libc::tcgetpgrp(fd) };
        foreground > 0 && foreground == ours
    };
    (io::stdin().is_terminal() && attached(io::stdin().as_raw_fd()))
        || (io::stdout().is_terminal() && attached(io::stdout().as_raw_fd()))
        || (io::stderr().is_terminal() && attached(io::stderr().as_raw_fd()))
        || File::open("/dev/tty").is_ok_and(|tty| attached(tty.as_raw_fd()))
}
