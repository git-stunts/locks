//! Signal delivery shared by the bounded Git runner and preview supervisor.
#![allow(unsafe_code)]

use std::io;

/// Deliver a signal to a private group created by the caller.
///
/// # Errors
///
/// Returns an error for a reserved ID, the caller's group, or a failed signal.
pub(crate) fn signal_private_group(id: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: getpgrp takes no arguments and cannot fail.
    if id <= 1 || id == unsafe { libc::getpgrp() } {
        return Err(io::Error::other("invalid private process group"));
    }
    // SAFETY: the negative target selects only the specified group. The
    // kernel validates the signal number and reports delivery failures.
    if unsafe { libc::kill(-id, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
