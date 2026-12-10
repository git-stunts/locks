"""Own a Linux PTY fixture session until its descendants have exited."""
import ctypes
import os
import signal
import subprocess
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)


@contextmanager
def adopt_fixture_orphans():
    # Linux reparents a dying process's descendants to the nearest subreaper.
    # Save this process-wide setting before launching the isolated PTY fixture.
    prctl = ctypes.CDLL(None, use_errno=True).prctl
    set_subreaper, get_subreaper = 36, 37
    previous = ctypes.c_int()

    def configure(operation, arg):
        if prctl(operation, arg, 0, 0, 0) == -1:
            err = ctypes.get_errno()
            raise OSError(err, os.strerror(err))

    configure(get_subreaper, ctypes.byref(previous))
    configure(set_subreaper, 1)
    try:
        yield
    finally:
        configure(set_subreaper, previous.value)


def reap_background_session(session):
    # Hold the PTY leader's zombie until the caller reaps it. This reserves
    # the session ID even while descendants are being adopted and reaped.
    os.kill(session, signal.SIGKILL)
    os.waitid(os.P_PID, session, os.WEXITED | os.WNOWAIT)
    children = Path('/proc/thread-self/children')
    while True:
        owned = [pid for pid in map(int, children.read_text().split())
                 if pid != session and os.getsid(pid) == session]
        if not owned:
            return
        # These are our direct children. Their IDs remain reserved until we
        # reap them; any children they forked are adopted before wait returns.
        for pid in owned:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
