"""Run with python3 ownership_window.py. Each case uses a fresh PTY session."""

import os
import signal
import subprocess
import sys
from contextlib import ExitStack


def expect(stream, value):
    actual = stream.readline().strip()
    if actual != str(value):
        raise RuntimeError(f"expected {value!r}, received {actual!r}")


def check_owner(fd, expected):
    actual = os.tcgetpgrp(fd)
    if actual != expected:
        raise RuntimeError(f"expected foreground group {expected}, observed {actual}")


def transfer(fd, group):
    old = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTTOU})
    try:
        os.tcsetpgrp(fd, group)
    finally:
        signal.pthread_sigmask(signal.SIG_SETMASK, old)


def actor(role, fd, wrapper):
    os.setpgid(0, 0)
    print("ready", flush=True)
    if role == "child":
        expect(sys.stdin, "observe")
        observed = os.tcgetpgrp(fd)
        print(observed, flush=True)
        expect(sys.stdin, "continue")
        if observed == wrapper:
            transfer(fd, os.getpgrp())
        print("finished", flush=True)
    sys.stdin.read()  # Keep this group alive until the controller closes the pipe.


def start_actor(stack, role, fd, wrapper=0):
    process = stack.enter_context(subprocess.Popen(
        [sys.executable, __file__, role, str(fd), str(wrapper)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, pass_fds=(fd,),
    ))
    stack.callback(process.stdin.close)
    expect(process.stdout, "ready")
    return process


def send(process, event):
    print(event, file=process.stdin, flush=True)


def session(terminal, reclaim):
    # Opening the slave as a new session leader acquires a controlling terminal.
    with ExitStack() as stack:
        fd = os.open(terminal, os.O_RDWR)
        stack.callback(os.close, fd)
        shell = os.getpgrp()
        check_owner(fd, shell)
        wrapper = start_actor(stack, "wrapper", fd)
        child = start_actor(stack, "child", fd, wrapper.pid)
        transfer(fd, wrapper.pid)
        send(child, "observe")
        expect(child.stdout, wrapper.pid)
        if reclaim:
            transfer(fd, shell)
        check_owner(fd, shell if reclaim else wrapper.pid)
        send(child, "continue")
        expect(child.stdout, "finished")
        check_owner(fd, child.pid)
        transfer(fd, shell)
        check_owner(fd, shell)
    if wrapper.returncode or child.returncode:
        raise RuntimeError("an actor exited unsuccessfully")
    before = "shell" if reclaim else "wrapper"
    print(f"observed=wrapper before_transfer={before} after_transfer=child restored=shell")


def run():
    for case in ("control", "reclaim"):
        master, slave = os.openpty()
        try:
            subprocess.run([sys.executable, __file__, "session", os.ttyname(slave), case],
                           start_new_session=True, check=True)
        finally:
            os.close(slave)
            os.close(master)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        run()
    elif sys.argv[1] == "session":
        session(sys.argv[2], sys.argv[3] == "reclaim")
    else:
        actor(sys.argv[1], int(sys.argv[2]), int(sys.argv[3]))
