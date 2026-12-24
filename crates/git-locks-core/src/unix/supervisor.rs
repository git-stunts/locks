//! The preview's one Unix boundary (git-stunts/locks#265): every `unsafe`
//! call of the crate, behind narrow operations that enforce their own safety
//! requirements. Nothing else in the crate may use `unsafe`; the workspace
//! lint denies it, and this module carries the only exception.
//!
//! It offers four things to the `with` supervisor, which stays in safe Rust:
//!
//! - [`SignalChannel`]: INT, TERM and CHLD handlers that record the signal in
//!   an atomic and write its number to a non-blocking self-pipe, and a
//!   [`SignalChannel::wait`] that sleeps in `poll` until a signal or a
//!   timeout. Installing it unblocks those signals; dropping it restores the
//!   caller's dispositions and mask. An INT or TERM the caller ignored stays
//!   ignored, so the command inherits that ignore, as under the Bash wrapper.
//!   INT and TERM also write to a second pipe, the cancellation pipe, which
//!   only a launching child reads (below). For `with`, TSTP records a stop
//!   request and wakes the supervisor without cancelling the launch.
//! - [`Terminal`]: the wrapper's controlling terminal, found on stdin,
//!   stdout, stderr or `/dev/tty`, whose foreground group is read and set
//!   with `tcgetpgrp` and `tcsetpgrp` (SIGTTOU blocked around each set), and
//!   compared with `getpgrp`; never through `ps` (git-stunts/locks#266).
//! - [`Group`]: the process group of a child that [`Group::spawn`] starts
//!   with `Command::process_group(0)`; [`Group::signal`] sends
//!   `kill(-pgid, …)` only to such a group, never to group 0, 1 or the
//!   wrapper's own. [`Group::stopped`] reports and consumes a stop of the
//!   child and its signal; [`Group::hand`] and [`Group::reclaim`] move the
//!   terminal's foreground to the group and back; [`stop_self`] stops the
//!   wrapper until it is continued.
//! - [`default_search_path`] and [`can_execute`]: system defaults and the
//!   invoking user's executable access for bare command search.
//!
//! Nothing here forks or executes by itself: the child is spawned by
//! `std::process::Command`, which keeps the wrapper's signal mask and resets
//! `SIGPIPE` in the child, and `exec` resets every handler this module
//! installs to its default.
//!
//! # Launch ordering (git-stunts/locks#266)
//!
//! `Command::spawn()` forks, runs the `pre_exec` gate in the child, and
//! returns only after the child's `exec` succeeded or failed. So the gate
//! must not wait for anything the parent does after `spawn()` returns: the
//! parent does nothing between fork and that return. The child therefore
//! performs the handoff itself, and every wait in the gate is on something
//! other than the parent:
//!
//! 1. Parent, before `spawn()`: finds the controlling terminal, opens the
//!    report pipe, and (test hooks only) opens the launch-gate FIFOs.
//! 2. Child, in std, before the gate: `setpgid(0, 0)`, so it leads group P.
//! 3. Child gate: resets this module's handlers to their defaults, so an
//!    INT or TERM in the window acts on the child as on the command. It
//!    catches SIGTSTP with a handler that does nothing, unless the caller
//!    ignored it: once the child holds the terminal, a Ctrl-Z reaches its
//!    group alone, and a child stopped before `exec` would leave the wrapper
//!    blocked in `spawn()` and the session hung. Such a Ctrl-Z is dropped;
//!    `exec` restores the default, so the command still stops on the next.
//! 4. Child gate: if the terminal's foreground group is still the wrapper's
//!    group G, it reports `h` and its PID on the report pipe, then
//!    `tcsetpgrp(tty, P)` with SIGTTOU blocked. If the foreground is not G
//!    (the wrapper runs in the background, or the caller's shell took the
//!    terminal back), it hands nothing: the command never takes the terminal
//!    from a group other than the wrapper's.
//! 5. Child gate, test hooks only: writes `closed` to `<gate>.ready` and
//!    waits in `poll` for the gate FIFO or the cancellation pipe. A `g` byte
//!    opens it; any other byte, or end of file once the test's writer is
//!    gone, fails the launch (`f`). The waits are on the test and on the
//!    wrapper's signal handler, which runs while `spawn()` blocks.
//! 6. Child gate: a byte on the cancellation pipe means INT or TERM reached
//!    the wrapper after it decided to launch: the gate reports `c` and fails,
//!    so the command never runs. A signal after this check reaches the
//!    command through forwarding, as it would one instruction after `exec`.
//! 7. Child: `exec`. The report pipe and the terminal descriptor close on it.
//! 8. Parent, after `spawn()`: reads the report to its end. On success the
//!    child owns the terminal if it reported `h`. On failure the parent
//!    gives the terminal back to G if group P (now empty) holds it, before
//!    it prints anything, and tells the caller whether the gate was
//!    cancelled (`c`), failed (`f`) or the `exec` failed (nothing).
//!
//! Every failure path restores the terminal: a failed handoff leaves it with
//! G; a cancelled or failed gate and a failed `exec` are restored in step 8;
//! a launched command's group gives it back when the command ends, when it
//! stops, and when supervision fails ([`crate::supervise`]). std reaps a
//! child whose `exec` failed, so none outlives a failed launch.
//!
//! Everything the gate calls is async-signal-safe: `sigaction`,
//! `pthread_sigmask`, `sigemptyset`, `sigaddset`, `getpgrp`,
//! `tcgetpgrp`, `tcsetpgrp`, `poll`, `read` and `write`, on integers the
//! parent captured before the fork. It allocates nothing, takes no lock,
//! reads no environment and formats nothing; its errors are
//! `io::Error::from_raw_os_error`, which does not allocate.

#![allow(unsafe_code)]

#[path = "group.rs"]
mod group;

use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

/// The standard system utility search path for an unset `PATH`.
pub(crate) fn default_search_path() -> Option<OsString> {
    // SAFETY: a null buffer and length 0 query the required size only.
    let length = unsafe { libc::confstr(libc::_CS_PATH, std::ptr::null_mut(), 0) };
    if length == 0 {
        return None;
    }
    let mut path = vec![0_u8; length];
    // SAFETY: path has length writable bytes and is live through the call.
    let written = unsafe { libc::confstr(libc::_CS_PATH, path.as_mut_ptr().cast(), length) };
    if written != length || path.pop() != Some(0) {
        return None;
    }
    Some(OsString::from_vec(path))
}

/// Whether the invoking user can execute `path`.
pub(crate) fn can_execute(path: &Path) -> bool {
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: path is a C string and is live through the access check.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

/// The write end of the installed channel's pipe, or -1.
static WRITE_END: AtomicI32 = AtomicI32::new(-1);
/// The write end of the installed channel's cancellation pipe, or -1.
static CANCEL_END: AtomicI32 = AtomicI32::new(-1);
/// The last INT or TERM the handler received since the channel was
/// installed, or 0.
static RECEIVED: AtomicI32 = AtomicI32::new(0);
/// Whether TSTP requested a job stop since the supervisor last checked.
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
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
    /// SIGSTOP, before the wrapper itself suspends.
    Suspend,
    /// SIGCONT, so a stopped member can act on a pending signal.
    Continue,
    /// SIGKILL.
    Kill,
    /// After the leader has been reaped, whether any group member remains.
    Probe,
}

impl GroupSignal {
    const fn number(self) -> libc::c_int {
        match self {
            Self::Forward(signal) => signal.number(),
            Self::Suspend => libc::SIGSTOP,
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
/// drops the byte, and the atomics still record INT, TERM or TSTP.
extern "C" fn record(number: libc::c_int) {
    let errno = errno_location();
    // SAFETY: `errno` points at this thread's errno slot (see
    // `errno_location`); reading and restoring it is async-signal-safe.
    let saved = unsafe { errno.read() };
    // Every handled signal number fits in a byte.
    let byte = u8::try_from(number).unwrap_or(0);
    let send = |fd: libc::c_int| {
        if fd >= 0 {
            // SAFETY: `fd` is the open, non-blocking write end of one of the
            // channel's pipes (it is set to -1 before the pipe closes), and
            // the buffer is one valid byte on this stack frame. `write` is
            // async-signal-safe.
            let _ = unsafe { libc::write(fd, (&raw const byte).cast::<libc::c_void>(), 1) };
        }
    };
    if Signal::from_number(number).is_some() {
        // Recorded before either byte is written, so whoever reads a byte
        // finds the signal recorded.
        RECEIVED.store(number, Ordering::SeqCst);
        send(CANCEL_END.load(Ordering::SeqCst));
    } else if number == libc::SIGTSTP {
        STOP_REQUESTED.store(true, Ordering::SeqCst);
    }
    send(WRITE_END.load(Ordering::SeqCst));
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

/// The signals every channel handles. Only `with` handles TSTP too.
const HANDLED: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGCHLD];

fn handled_signals(job_control: bool) -> impl Iterator<Item = libc::c_int> {
    HANDLED
        .into_iter()
        .chain(job_control.then_some(libc::SIGTSTP))
}

/// `number`'s current disposition.
fn current(number: libc::c_int) -> io::Result<libc::sigaction> {
    // SAFETY: a zeroed `sigaction` is a valid value of the C struct for
    // `sigaction` to overwrite; a null new action only queries; `number` is
    // one of the channel's handled signals.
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
    // of the channel's handled signals, all catchable.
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

/// Unblock the handled signals in the calling thread; the mask before.
fn unblock(job_control: bool) -> io::Result<libc::sigset_t> {
    // SAFETY: both sets are zeroed values of the C type, initialized by
    // `sigemptyset`/`sigaddset` or filled by `pthread_sigmask` before use;
    // every number is a valid signal.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        for number in handled_signals(job_control) {
            libc::sigaddset(&raw mut set, number);
        }
        let error = libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, &raw mut old);
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        Ok(old)
    }
}

/// A pipe whose ends are non-blocking and close on `exec`: (read, write).
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1 as libc::c_int; 2];
    // SAFETY: `fds` is a valid two-element array for `pipe` to fill.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pipe` succeeded, so both descriptors are open and owned by
    // nothing else; each is wrapped exactly once.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    configure(read.as_raw_fd())?;
    configure(write.as_raw_fd())?;
    Ok((read, write))
}

/// The installed INT, TERM and CHLD handlers and the read ends of their
/// pipes. Dropping it restores every disposition it changed and the signal
/// mask before the pipes close.
pub(crate) struct SignalChannel {
    read: File,
    write_end: OwnedFd,
    /// The cancellation pipe: one byte per INT or TERM, read only by a
    /// launching child's gate (see the module's launch ordering).
    cancel_read: OwnedFd,
    cancel_write: OwnedFd,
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
    /// The pipes, a handler or the mask could not be set up, or a channel is
    /// installed.
    pub(crate) fn install() -> io::Result<Self> {
        Self::install_handlers(false)
    }

    /// Install the channel for `with`, recording TSTP as a job stop request.
    /// A caller's ignored TSTP stays ignored.
    ///
    /// # Errors
    ///
    /// The pipes, a handler or the mask could not be set up, or a channel is
    /// already installed.
    pub(crate) fn install_with_stops() -> io::Result<Self> {
        Self::install_handlers(true)
    }

    fn install_handlers(job_control: bool) -> io::Result<Self> {
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return Err(io::Error::other("a signal channel is already installed"));
        }
        let pipes = pipe().and_then(|signals| Ok((signals, pipe()?)));
        let ((read, write), (cancel_read, cancel_write)) = match pipes {
            Ok(pipes) => pipes,
            Err(error) => {
                INSTALLED.store(false, Ordering::SeqCst);
                return Err(error);
            }
        };
        // From here on, `Drop` undoes whatever has been set up.
        let mut channel = Self {
            read: File::from(read),
            write_end: write,
            cancel_read,
            cancel_write,
            saved: Vec::new(),
            mask: None,
        };
        RECEIVED.store(0, Ordering::SeqCst);
        STOP_REQUESTED.store(false, Ordering::SeqCst);
        WRITE_END.store(channel.write_end.as_raw_fd(), Ordering::SeqCst);
        CANCEL_END.store(channel.cancel_write.as_raw_fd(), Ordering::SeqCst);
        for number in handled_signals(job_control) {
            let old = current(number)?;
            if number != libc::SIGCHLD && old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            handle(number)?;
            channel.saved.push((number, old));
        }
        channel.mask = Some(unblock(job_control)?);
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

    /// Consume a TSTP request. This never affects INT or TERM status.
    #[expect(
        clippy::unused_self,
        reason = "only an installed channel records stop requests"
    )]
    pub(crate) fn take_stop_request(&self) -> bool {
        STOP_REQUESTED.swap(false, Ordering::SeqCst)
    }

    /// Sleep until a handled signal arrives or `timeout` passes (`None`: no
    /// timeout), then return every INT and TERM read from the pipe, in order.
    /// CHLD and TSTP only wake the caller. The TSTP request stays available
    /// through [`Self::take_stop_request`].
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
        CANCEL_END.store(-1, Ordering::SeqCst);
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

/// The foreground process group of `fd` when it is the caller's controlling
/// terminal and has one.
fn foreground_of(fd: RawFd) -> Option<libc::pid_t> {
    // SAFETY: `tcgetpgrp` only reads the terminal's foreground group; a
    // descriptor that is closed or not the caller's controlling terminal is
    // reported as an error (-1), never UB. Async-signal-safe.
    let group = unsafe { libc::tcgetpgrp(fd) };
    (group > 0).then_some(group)
}

/// Make `group` the foreground group of the terminal `tty`, with SIGTTOU
/// blocked in the calling thread so a caller outside the foreground group is
/// not stopped, then restore the thread's mask. Async-signal-safe: the
/// launching child's gate calls it.
fn give(tty: RawFd, group: libc::pid_t) -> io::Result<()> {
    // SAFETY: zeroed `sigset_t` values are valid for `sigemptyset` and
    // `sigaddset` to initialize and for `pthread_sigmask` to fill; `old` is
    // filled before it is restored. `tcsetpgrp` takes plain integers and
    // reports a bad descriptor or group as an error. `errno` is read right
    // after `tcsetpgrp`; `pthread_sigmask` returns its error and leaves
    // `errno` alone.
    unsafe {
        let mut ttou: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut ttou);
        libc::sigaddset(&raw mut ttou, libc::SIGTTOU);
        let blocked = libc::pthread_sigmask(libc::SIG_BLOCK, &raw const ttou, &raw mut old);
        if blocked != 0 {
            return Err(io::Error::from_raw_os_error(blocked));
        }
        let result = if libc::tcsetpgrp(tty, group) == 0 {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(errno_location().read()))
        };
        libc::pthread_sigmask(libc::SIG_SETMASK, &raw const old, std::ptr::null_mut());
        result
    }
}

/// The wrapper's controlling terminal, through a descriptor of its own that
/// closes on `exec`: a copy of stdin, stdout or stderr when one of them is
/// the controlling terminal, else `/dev/tty` opened for reading (enough for
/// `tcsetpgrp`, and allowed where a sandbox denies writing it).
pub(crate) struct Terminal {
    fd: OwnedFd,
}

impl Terminal {
    /// The controlling terminal, whoever holds its foreground; `None`
    /// without one.
    pub(crate) fn controlling() -> Option<Self> {
        for fd in [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO] {
            if foreground_of(fd).is_none() {
                continue;
            }
            // SAFETY: `fd` is open (`tcgetpgrp` succeeded on it), and
            // `F_DUPFD_CLOEXEC` returns a new descriptor that nothing else
            // owns, wrapped exactly once.
            let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
            if copy >= 0 {
                // SAFETY: as above.
                return Some(Self {
                    fd: unsafe { OwnedFd::from_raw_fd(copy) },
                });
            }
        }
        let tty = File::open("/dev/tty").ok()?;
        foreground_of(tty.as_raw_fd())?;
        Some(Self { fd: tty.into() })
    }

    fn foreground(&self) -> Option<libc::pid_t> {
        foreground_of(self.fd.as_raw_fd())
    }

    /// Whether the wrapper's own group holds the terminal's foreground.
    pub(crate) fn owned(&self) -> bool {
        self.foreground() == Some(own_group())
    }
}

/// How a launching child stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// SIGTTIN or SIGTTOU: it used a terminal whose foreground it lacks.
    Terminal,
    /// Any other stop, such as Ctrl-Z (SIGTSTP) or SIGSTOP.
    Other,
}

/// Why [`Group::spawn`] did not launch the command.
#[derive(Debug)]
pub(crate) enum SpawnError {
    /// The process could not be created or the command not executed.
    Exec(io::Error),
    /// INT or TERM reached the wrapper during the launch; the command never
    /// ran.
    Cancelled,
    /// The launch gate failed (the terminal handoff, or the test gate); the
    /// command never ran.
    Gate(io::Error),
}

/// The test hooks' launch gate, opened by the parent before the fork: the
/// child writes `closed` to `ready`, then waits for one byte on `gate`.
pub(crate) struct LaunchGate {
    pub(crate) ready: File,
    pub(crate) gate: File,
}

/// What the child's gate uses: integers captured before the fork, -1 for
/// none, so the gate allocates nothing.
#[derive(Clone, Copy)]
struct Plan {
    /// The terminal to hand over.
    terminal: RawFd,
    /// The wrapper's group, which must hold the foreground for a handoff.
    caller: libc::pid_t,
    /// The read end of the cancellation pipe.
    cancel: RawFd,
    /// The write end of the report pipe.
    report: RawFd,
    /// The test gate's `ready` and `gate` descriptors.
    ready: RawFd,
    gate: RawFd,
}

/// Report bytes: `HANDED` and the child's PID (native byte order) before
/// the handoff, then `CANCELLED` or `FAILED` when the gate fails.
const HANDED: u8 = b'h';
const CANCELLED: u8 = b'c';
const FAILED: u8 = b'f';

/// Write `bytes` to `fd`, ignoring the result. Async-signal-safe.
fn put(fd: RawFd, bytes: &[u8]) {
    // SAFETY: the buffer is valid for `bytes.len()` bytes; a bad descriptor
    // is reported as an error, which is ignored.
    let _ = unsafe { libc::write(fd, bytes.as_ptr().cast::<libc::c_void>(), bytes.len()) };
}

/// Whether `fd` is readable (or at end of file) within `timeout`
/// milliseconds (-1: no limit); `None` when `poll` failed with other than
/// `EINTR`, which is retried. Async-signal-safe.
fn ready_to_read(fds: &mut [libc::pollfd], timeout: libc::c_int) -> Option<()> {
    let count = libc::nfds_t::try_from(fds.len()).unwrap_or(0);
    loop {
        // SAFETY: `fds` is a valid slice of `pollfd` for the whole call, and
        // `count` is its length.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) };
        if ready >= 0 {
            return Some(());
        }
        // SAFETY: `errno_location` is this thread's errno slot.
        if unsafe { errno_location().read() } != libc::EINTR {
            return None;
        }
    }
}

/// Whether INT or TERM has written to the cancellation pipe. Does not wait.
fn cancelled(cancel: RawFd) -> bool {
    let mut fds = [libc::pollfd {
        fd: cancel,
        events: libc::POLLIN,
        revents: 0,
    }];
    ready_to_read(&mut fds, 0).is_some() && fds[0].revents & libc::POLLIN != 0
}

/// Reset every disposition this module installed to the default, as `exec`
/// would. Async-signal-safe.
fn default_dispositions() {
    let ours = record as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for number in handled_signals(true) {
        // SAFETY: zeroed `sigaction` values are valid for the kernel to fill
        // or to install (`SIG_DFL` with an empty mask); `number` is one of
        // the channel's handled signals.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(number, std::ptr::null(), &raw mut old) == 0
                && old.sa_sigaction == ours
            {
                let default: libc::sigaction = std::mem::zeroed();
                libc::sigaction(number, &raw const default, std::ptr::null_mut());
            }
        }
    }
}

/// Does nothing: the launching child's SIGTSTP handler until `exec`.
extern "C" fn drop_stop(_: libc::c_int) {}

/// Catch SIGTSTP with [`drop_stop`] if its disposition is the default, so
/// a Ctrl-Z that reaches the launching child after it took the terminal
/// cannot stop it before `exec` (launch ordering, step 3). `exec` resets a
/// caught signal to the default, so the command sees the disposition it
/// inherited; an ignored SIGTSTP stays ignored. Async-signal-safe.
fn drop_stops_until_exec() {
    // SAFETY: zeroed `sigaction` values are valid for the kernel to fill or
    // to install; the mask is initialized with `sigemptyset`; `drop_stop` is
    // an `extern "C" fn(c_int)` that does nothing, so it is async-signal-safe.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGTSTP, std::ptr::null(), &raw mut old) == 0
            && old.sa_sigaction == libc::SIG_DFL
        {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = drop_stop as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(libc::SIGTSTP, &raw const action, std::ptr::null_mut());
        }
    }
}

/// The test gate's wait (launch ordering, step 5): `Ok(())` on a `g` byte,
/// `Err(true)` on a cancellation, `Err(false)` on any other byte, end of
/// file or a failed wait. Async-signal-safe.
fn hold(plan: Plan) -> Result<(), bool> {
    put(plan.ready, b"closed\n");
    let mut fds = [
        libc::pollfd {
            fd: plan.gate,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: plan.cancel,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    ready_to_read(&mut fds, -1).ok_or(false)?;
    if fds[1].revents & libc::POLLIN != 0 {
        return Err(true);
    }
    let mut byte = 0_u8;
    loop {
        // SAFETY: the buffer is one valid byte on this stack frame.
        let read = unsafe { libc::read(plan.gate, (&raw mut byte).cast::<libc::c_void>(), 1) };
        // SAFETY: `errno_location` is this thread's errno slot.
        if read < 0 && unsafe { errno_location().read() } == libc::EINTR {
            continue;
        }
        return if read == 1 && byte == b'g' {
            Ok(())
        } else {
            Err(false)
        };
    }
}

/// The launching child's gate, between `setpgid` and `exec` (launch
/// ordering, steps 3 to 6). Async-signal-safe throughout.
fn launch_gate(plan: Plan) -> io::Result<()> {
    default_dispositions();
    drop_stops_until_exec();
    if plan.terminal >= 0 && foreground_of(plan.terminal) == Some(plan.caller) {
        let me = own_group();
        let pid = me.to_ne_bytes();
        put(plan.report, &[HANDED, pid[0], pid[1], pid[2], pid[3]]);
        if let Err(error) = give(plan.terminal, me) {
            put(plan.report, &[FAILED]);
            return Err(error);
        }
    }
    if plan.gate >= 0 {
        match hold(plan) {
            Ok(()) => {}
            Err(true) => {
                put(plan.report, &[CANCELLED]);
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Err(false) => {
                put(plan.report, &[FAILED]);
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
        }
    }
    if cancelled(plan.cancel) {
        put(plan.report, &[CANCELLED]);
        return Err(io::Error::from_raw_os_error(libc::ECANCELED));
    }
    Ok(())
}

/// What the child reported (launch ordering, step 8).
struct Report {
    /// The child's group, when it handed itself the terminal.
    handed: Option<libc::pid_t>,
    /// `CANCELLED` or `FAILED`, when the gate failed.
    outcome: Option<u8>,
}

impl Report {
    /// Read the report to its end. Every write end is closed by now: the
    /// parent's by the caller, the child's by `exec` or by its exit, which
    /// `spawn()` has waited for.
    fn read(read: OwnedFd) -> Self {
        let mut bytes = Vec::new();
        let _ = File::from(read).read_to_end(&mut bytes);
        let (handed, rest) = match bytes.split_first() {
            Some((&HANDED, rest)) if rest.len() >= 4 => {
                let pid = [rest[0], rest[1], rest[2], rest[3]];
                (Some(libc::pid_t::from_ne_bytes(pid)), &rest[4..])
            }
            _ => (None, bytes.as_slice()),
        };
        Self {
            handed,
            outcome: rest.first().copied(),
        }
    }

    /// Give the terminal back to the wrapper's group if the failed child's
    /// group still holds it.
    fn restore(&self, terminal: Option<&Terminal>) {
        if let (Some(terminal), Some(group)) = (terminal, self.handed) {
            let _ = Group(group).reclaim(terminal);
        }
    }
}

/// The process group a child leads because [`Group::spawn`] started it with
/// `process_group(0)`. Its ID is never 0, 1 or the wrapper's own group, so
/// [`Group::signal`] cannot reach the wrapper or every process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Group(libc::pid_t);

impl Group {
    /// Spawn `command` as the leader of a new process group, handing it
    /// `terminal`'s foreground before it executes when the wrapper's group
    /// holds it, in the order the module's launch ordering describes.
    /// `gate` is the test hooks' launch gate.
    ///
    /// # Errors
    ///
    /// The launch was cancelled, its gate failed, the command could not be
    /// executed, or the child cannot name a group other than the wrapper's
    /// (it is then killed and reaped). The terminal is back with the
    /// wrapper's group in each case, and no child remains.
    pub(crate) fn spawn(
        command: &mut Command,
        terminal: Option<&Terminal>,
        channel: &SignalChannel,
        gate: Option<&LaunchGate>,
    ) -> Result<(Child, Self), SpawnError> {
        let (report_read, report_write) = pipe().map_err(SpawnError::Exec)?;
        let plan = Plan {
            terminal: terminal.map_or(-1, |terminal| terminal.fd.as_raw_fd()),
            caller: own_group(),
            cancel: channel.cancel_read.as_raw_fd(),
            report: report_write.as_raw_fd(),
            ready: gate.map_or(-1, |gate| gate.ready.as_raw_fd()),
            gate: gate.map_or(-1, |gate| gate.gate.as_raw_fd()),
        };
        command.process_group(0);
        // SAFETY: the closure runs in the forked child before `exec`. It
        // calls only `launch_gate`, which is async-signal-safe (module docs),
        // on the integers in `plan`; their descriptors stay open in the
        // parent until `spawn()` returns, so they are open in the child.
        unsafe {
            command.pre_exec(move || launch_gate(plan));
        }
        let spawned = command.spawn();
        drop(report_write);
        let report = Report::read(report_read);
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                report.restore(terminal);
                return Err(match report.outcome {
                    Some(CANCELLED) => SpawnError::Cancelled,
                    Some(FAILED) => SpawnError::Gate(error),
                    _ => SpawnError::Exec(error),
                });
            }
        };
        let group = libc::pid_t::try_from(child.id())
            .ok()
            .filter(|id| *id > 1 && *id != own_group());
        if let Some(id) = group {
            return Ok((child, Self(id)));
        }
        let _ = child.kill();
        let _ = child.wait();
        report.restore(terminal);
        Err(SpawnError::Exec(io::Error::other(
            "the command cannot lead a separate process group",
        )))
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
        #[cfg(target_os = "linux")]
        if signal == GroupSignal::Probe {
            let target = group::private_group_target(self.0)?;
            // The stop loop probes only after Child has reaped the leader and
            // preserved its status. A namespace init or existing subreaper
            // may also own exited descendants. Only consume statuses for
            // children in this group; foreign children cannot be reaped here.
            // SAFETY: target is a negative group ID below -1, the status
            // pointer may be null, and WNOHANG never waits for a live child.
            // Limit each pass so new orphan exits cannot starve signal and
            // grace processing. A nonempty group is probed again by the loop.
            for _ in 0..32 {
                if unsafe { libc::waitpid(target, std::ptr::null_mut(), libc::WNOHANG) } <= 0 {
                    break;
                }
            }
        }
        match group::signal_private_group(self.0, signal.number()) {
            Ok(()) => Ok(true),
            Err(error) => group_signal_error(error),
        }
    }

    /// Observe exit without reaping the leader and releasing the group's identity.
    pub(crate) fn leader_exited(self) -> io::Result<bool> {
        let id = libc::id_t::try_from(self.0).map_err(io::Error::other)?;
        loop {
            // SAFETY: waitid fills a zero-initialized siginfo_t. WNOWAIT leaves
            // the direct child waitable and WNOHANG reports no event with PID 0.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                if libc::waitid(
                    libc::P_PID,
                    id,
                    &raw mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                ) == 0
                {
                    return Ok(info.si_pid() != 0);
                }
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    /// How the group's leader, the spawned child, has stopped since the
    /// last call, if it has; the stop is consumed. Its exit is left for
    /// `Child`.
    ///
    /// # Errors
    ///
    /// `waitid` failed for another reason than the child being gone.
    pub(crate) fn stopped(self) -> io::Result<Option<Stop>> {
        let Ok(id) = libc::id_t::try_from(self.0) else {
            return Ok(None);
        };
        // SAFETY: a zeroed `siginfo_t` is a valid value for `waitid` to fill;
        // `WSTOPPED | WNOHANG` without `WEXITED` neither blocks nor reaps.
        // `si_pid` and `si_status` read the fields `waitid` sets (`si_pid` is
        // 0 when nothing changed; for a stop, `si_status` is its signal).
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
                    Ok(None)
                } else {
                    Err(error)
                };
            }
            if info.si_pid() == 0 {
                return Ok(None);
            }
            Ok(Some(match info.si_status() {
                libc::SIGTTIN | libc::SIGTTOU => Stop::Terminal,
                _ => Stop::Other,
            }))
        }
    }

    /// Give `terminal`'s foreground to this group.
    ///
    /// # Errors
    ///
    /// `tcsetpgrp` failed.
    pub(crate) fn hand(self, terminal: &Terminal) -> io::Result<()> {
        give(terminal.fd.as_raw_fd(), self.0)
    }

    /// Give `terminal`'s foreground back to the wrapper's group if this
    /// group holds it, even once it has no member; a foreground another
    /// group took is left alone.
    ///
    /// # Errors
    ///
    /// `tcsetpgrp` failed.
    pub(crate) fn reclaim(self, terminal: &Terminal) -> io::Result<()> {
        if terminal.foreground() == Some(self.0) {
            give(terminal.fd.as_raw_fd(), own_group())
        } else {
            Ok(())
        }
    }
}

fn group_signal_error(error: io::Error) -> io::Result<bool> {
    match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(false),
        Some(libc::EPERM) => Ok(true),
        _ => Err(error),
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

#[cfg(test)]
mod tests {
    use std::io;

    use super::group_signal_error;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reaped_leaders_group_retains_live_members_and_reaps_owned_zombies() {
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};

        let mut leader = Command::new("cat")
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn group leader");
        let group = super::Group(i32::try_from(leader.id()).expect("PID fits pid_t"));
        let mut member = Command::new("cat")
            .process_group(group.0)
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn live group member");
        drop(leader.stdin.take());
        assert!(leader.wait().expect("reap group leader").success());
        let live = group.signal(super::GroupSignal::Probe);
        drop(member.stdin.take());
        let mut status = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
        // SAFETY: this is our child and the output points to writable siginfo storage.
        // WNOWAIT leaves its status for the group's cleanup probe.
        assert_eq!(
            unsafe {
                libc::waitid(
                    libc::P_PID,
                    member.id(),
                    status.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            },
            0
        );
        let empty = group.signal(super::GroupSignal::Probe);
        let remaining = member.wait(); // also cleans up if the probe regresses
        assert!(live.expect("probe live group"));
        assert!(!empty.expect("probe exited group"));
        assert_eq!(remaining.unwrap_err().raw_os_error(), Some(libc::ECHILD));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_zombie_kept_by_another_parent_still_gets_the_conservative_grace() {
        use std::io::{BufRead as _, BufReader};
        use std::os::unix::process::CommandExt as _;
        use std::process::{Command, Stdio};

        let mut leader = Command::new("cat")
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .expect("spawn group leader");
        let group = super::Group(i32::try_from(leader.id()).expect("PID fits pid_t"));
        // This parent stays outside the group and alone owns the zombie.
        let mut parent = Command::new("python3")
            .args([
                "-c",
                r"import os, sys
pid = os.fork()
if pid == 0:
    os.setpgid(0, int(sys.argv[1]))
    os._exit(0)
info = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOWAIT)
assert info.si_status == 0
print('zombie', flush=True)
sys.stdin.read()
os.waitpid(pid, 0)",
            ])
            .arg(group.0.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn owning parent");
        let mut event = String::new();
        BufReader::new(parent.stdout.take().unwrap())
            .read_line(&mut event)
            .unwrap();
        assert_eq!(event, "zombie\n");
        drop(leader.stdin.take());
        assert!(leader.wait().unwrap().success());
        let foreign = group.signal(super::GroupSignal::Probe);
        drop(parent.stdin.take());
        assert!(parent.wait().unwrap().success());
        assert!(foreign.expect("foreign zombie keeps the group"));
        assert!(
            !group
                .signal(super::GroupSignal::Probe)
                .expect("empty group")
        );
    }

    #[test]
    fn a_group_that_denies_signalling_is_still_present() {
        assert!(
            group_signal_error(io::Error::from_raw_os_error(libc::EPERM))
                .expect("permission denial means the process group is still present")
        );
        assert!(
            !group_signal_error(io::Error::from_raw_os_error(libc::ESRCH))
                .expect("an absent process group is gone")
        );
        assert_eq!(
            group_signal_error(io::Error::from_raw_os_error(libc::EINVAL))
                .expect_err("an unexpected error must reach the caller")
                .raw_os_error(),
            Some(libc::EINVAL)
        );
    }
}
