//! Cancellation-aware readiness for bounded Git pipes.
#![allow(unsafe_code)]

use std::io;
use std::os::fd::{AsRawFd, RawFd};

/// Mark `fd` non-blocking so a post-poll write or read cannot block past cancellation.
pub(crate) fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: F_GETFL/F_SETFL take and return flag integers; an invalid fd is EBADF.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Wait for pipe readiness or for the coordinator to close the cancellation pipe.
/// Each data pipe has one worker. `POLLOUT` only promises one writable byte; callers
/// must use a non-blocking descriptor so a larger write cannot block after poll.
pub(crate) fn pipe_ready(
    pipe: &impl AsRawFd,
    cancel: &std::io::PipeReader,
    events: libc::c_short,
) -> io::Result<()> {
    let mut fds = [
        libc::pollfd {
            fd: cancel.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: pipe.as_raw_fd(),
            events,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: the array holds two initialized entries with borrowed live descriptors.
        let result = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if fds[0].revents != 0 {
            return Err(io::Error::other("bounded Git I/O cancelled"));
        }
        return Ok(());
    }
}
