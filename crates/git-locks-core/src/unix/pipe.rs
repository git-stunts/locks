//! Cancellation-aware readiness for bounded Git pipes.
#![allow(unsafe_code)]

use std::io;

/// Wait for pipe readiness or for the coordinator to close the cancellation pipe.
/// Each data pipe has one worker. Limiting writes to `PIPE_BUF` avoids blocking
/// after poll reports space on an otherwise full pipe.
pub(crate) fn pipe_ready(
    pipe: &impl std::os::fd::AsRawFd,
    cancel: &std::io::PipeReader,
    events: libc::c_short,
) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;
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
