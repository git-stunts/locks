#!/usr/bin/env python3
"""Run `with` on a terminal inside a macOS seatbelt sandbox that forbids setuid exec, with an exec trace.

git-stunts/locks#266, the sandbox acceptance of #146 (#125's reproduction). Every seatbelt profile forbids
executing a setuid binary (`forbidden-exec-sugid`), so `/bin/ps`, which is setuid root on macOS, cannot run inside
one. This profile allows everything else and reports every exec (`process-exec*` with `report`); `log stream`
records the reports, which form the exec trace. The run happens in a pseudo-terminal session this script creates,
so the wrapper owns its terminal's foreground; it touches no other terminal.

Every wait is an event: the `log stream` header, a marker read from the terminal, process exit, and a final exec
of a uniquely named file whose report closes the trace.

Usage (macOS, no Docker):  python3 docs/studies/rust-with-terminal/sandbox.py --executable PATH --out DIR
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import pty
import re
import subprocess
import tempfile
import uuid

PROFILE = '(version 1)\n(allow default)\n(allow process-exec* (with report))\n'
COMMAND = '''import os, sys
print('FOREGROUND' if os.tcgetpgrp(0) == os.getpgrp() else 'BACKGROUND', flush=True)
print('COMMAND-RAN:' + input(), flush=True)
sys.exit(7)
'''


def read_until(stream, pattern):
    """Lines of `stream` up to and including the first that matches `pattern`."""
    lines = []
    for line in stream:
        lines.append(line.rstrip('\n'))
        if re.search(pattern, line):
            return lines
    raise AssertionError(f'log stream ended before {pattern!r}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--executable', required=True)
    parser.add_argument('--out', required=True)
    args = parser.parse_args()
    executable = os.path.abspath(args.executable)
    with tempfile.TemporaryDirectory(prefix='locks-266-') as tmp:
        base = Path(tmp).resolve()
        (base / 'profile.sb').write_text(PROFILE)
        (base / 'command.py').write_text(COMMAND)
        repo = base / 'repo'
        subprocess.run(['git', 'init', '-q', str(repo)], check=True)
        # Scripts of their own, so each exec report names them (a symlink is reported by its target): `mid` closes
        # the wrapper's trace, `end` the control's.
        nonce = uuid.uuid4().hex
        mid, end = base / f'mid-{nonce}', base / f'end-{nonce}'
        for marker in (mid, end):
            marker.write_text('#!/bin/sh\n:\n')
            marker.chmod(0o755)
        env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
        env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
                   TMPDIR=str(base))
        # `log stream` buffers its output into a pipe; on a pseudo-terminal of its own it writes each line at once.
        primary, secondary = pty.openpty()
        stream = subprocess.Popen(['/usr/bin/log', 'stream', '--style', 'compact',
                                   '--predicate', 'process == "kernel" AND eventMessage BEGINSWITH "Sandbox:"'],
                                  stdin=subprocess.DEVNULL, stdout=secondary, stderr=secondary, start_new_session=True)
        os.close(secondary)
        lines = os.fdopen(primary, 'r', errors='replace')
        try:
            header = read_until(lines, r'Filtering the log data')
            pid, fd = pty.fork()
            if pid == 0:
                os.chdir(repo)
                os.execve('/usr/bin/sandbox-exec',
                          ['sandbox-exec', '-f', str(base / 'profile.sb'), executable, 'with', '--job', 'probe-1',
                           '--holder', 'probe', '--ttl', '30', 'x/', '--', 'python3', str(base / 'command.py')], env)
            output = b''
            while b'FOREGROUND' not in output and b'BACKGROUND' not in output:
                chunk = os.read(fd, 65536)
                assert chunk, output
                output += chunk
            os.write(fd, b'typed\n')
            while True:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    break  # PTY EIO after the last slave closes.
                if not chunk:
                    break
                output += chunk
            _, status = os.waitpid(pid, 0)
            os.close(fd)
            sandboxed = ['/usr/bin/sandbox-exec', '-f', str(base / 'profile.sb')]
            subprocess.run([*sandboxed, str(mid)], check=True)
            trace = read_until(lines, re.escape(mid.name))
            # The control: the same profile refuses the setuid `/bin/ps` the Bash wrapper runs.
            control = subprocess.run([*sandboxed, '/bin/ps', '-o', 'pgid=', '-p', str(os.getpid())],
                                     capture_output=True, text=True, check=False)
            subprocess.run([*sandboxed, str(end)], check=True)
            control_trace = read_until(lines, re.escape(end.name))
        finally:
            stream.terminate()
            stream.wait()
            lines.close()
        listing = subprocess.run([executable, 'list'], env=env, cwd=repo, capture_output=True, text=True, check=False)
        text = output.decode(errors='replace')
        execs = [line for line in trace if 'process-exec' in line]
        report = {
            'header': {'platform': platform.platform(), 'macos': subprocess.run(
                ['sw_vers', '-productVersion'], capture_output=True, text=True, check=False).stdout.strip(),
                'executable': executable,
                'beside_executable_sha256': {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                                             for path in sorted(Path(executable).parent.iterdir()) if path.is_file()},
                'profile': PROFILE, 'log_stream_header': header},
            'exit_status': os.waitstatus_to_exitcode(status),
            'command_in_foreground': 'FOREGROUND' in text,
            'command_ran': 'COMMAND-RAN:typed' in text,
            'with_failed': 'with-failed' in text,
            'reservation_released': listing.returncode == 0 and listing.stdout == '',
            'exec_trace': execs,
            'ps_executed': any(re.search(r'process-exec\S* \S*/ps$', line) for line in execs),
            'sugid_denials': [line for line in trace if 'forbidden-exec-sugid' in line],
            'control_ps_status': control.returncode,
            'control_ps_stderr': control.stderr.strip(),
            'control_trace': [line for line in control_trace if 'Sandbox:' in line],
            'transcript': text,
        }
        parent = str(Path(executable).parent)
        replacements = [(str(base), '<run>'), ('/private' + parent, '<candidate>'), (parent, '<candidate>'),
                        (os.path.realpath(parent), '<candidate>'), (str(Path.home()), '~')]
        encoded = json.dumps(report, indent=2)
        for old, new in replacements:
            encoded = encoded.replace(json.dumps(old)[1:-1], new)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / 'native-sandbox-report.json').write_text(encoded + '\n')
    summary = {key: report[key] for key in ('exit_status', 'command_in_foreground', 'command_ran', 'with_failed',
                                             'reservation_released', 'ps_executed', 'control_ps_status')}
    summary['execs'] = len(report['exec_trace'])
    summary['sugid_denials'] = len(report['sugid_denials'])
    summary['control_sugid_denials'] = sum('forbidden-exec-sugid' in line for line in report['control_trace'])
    print(json.dumps(summary))


if __name__ == '__main__':
    main()
