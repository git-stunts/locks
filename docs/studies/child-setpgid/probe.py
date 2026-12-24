#!/usr/bin/env python3
"""Probe the `with` supervisor for `child setpgid` under the terminal conditions of git-stunts/locks#139.

Each attempt runs in a pseudo-terminal session this probe creates (or, for the no-terminal condition, a new
session without one), with its own temporary repository and store, and removes them afterwards. It never touches
another terminal. Every wait is an event: a marker read from the terminal, a FIFO open, or process exit.

Docker (Linux evidence):  python3 scripts/docker-run.py python3 docs/studies/child-setpgid/probe.py
Native (macOS evidence):  python3 docs/studies/child-setpgid/probe.py --executable PATH --out DIR [--repeat N]
"""
import argparse
import hashlib
import json
import os
import platform
import pty
import re
import select
import shlex
import shutil
import signal
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
PROMPT = rb'@@P@@ '
WARNING = re.compile(r'child setpgid')
JOB_CONTROL_TEXT = re.compile(r'git-locks-(supervisor|command)|setpgid|no job control|tcsetpgrp|Stopped +BASH_ENV|line \d+: +\d+ ')
COMMAND = '''import json, os, signal, subprocess, sys
from pathlib import Path
base = Path(sys.argv[1])
def caught(signum, _):
    (base / f'signal-{signum}').touch()
    sys.exit(128 + signum)
signal.signal(signal.SIGINT, caught)
signal.signal(signal.SIGTERM, caught)
child = subprocess.Popen(['sleep', '300'])
(base / 'identity').write_text(json.dumps({'pid': os.getpid(), 'pgrp': os.getpgrp(), 'child': child.pid}))
print('COMMAND-READY', flush=True)
with open(base / 'gate') as gate:
    gate.readline()
line = sys.stdin.readline()
print('COMMAND-INPUT:' + line.strip(), flush=True)
if sys.argv[2] == 'lose':
    subprocess.run([sys.argv[3], 'release', '--job', 'w'], stdout=subprocess.DEVNULL, check=True)
sys.exit(17)
'''


def proc(pid):
    """One `ps` row: the fields the issue names (pid, pgid, tpgid, sess, stat) plus ppid and argv."""
    result = subprocess.run(['ps', '-o', 'pid=,ppid=,pgid=,tpgid=,sess=,stat=,args=', '-p', str(pid)],
                            capture_output=True, text=True, check=False)
    if result.returncode or not result.stdout.strip():
        return None
    fields = result.stdout.split(None, 6)
    return {'pid': int(fields[0]), 'ppid': int(fields[1]), 'pgid': int(fields[2]), 'tpgid': int(fields[3]),
            'sess': fields[4], 'stat': fields[5], 'args': fields[6].strip() if len(fields) > 6 else ''}


def alive(pid):
    row = proc(pid)
    return row is not None and not row['stat'].startswith('Z')


LAYOUT = {'roles': ('command', 'command-shell', 'supervisor', 'wrapper')}


def lineage(base, top):
    """The command's ordinary descendant, the command, and each ancestor up to `top`."""
    identity = json.loads((base / 'identity').read_text())
    rows = [dict(proc(identity['child']) or {'pid': identity['child'], 'stat': 'gone'}, role='descendant')]
    pid, roles = identity['pid'], iter(LAYOUT['roles'])
    while pid > 1:
        row = proc(pid)
        if row is None:
            break
        row['role'] = next(roles, 'ancestor')
        rows.append(row)
        if pid == top:
            break
        pid = row['ppid']
    return rows


def descendants(top):
    """Every process below `top`, as `ps` rows; for moments when the command has not run, so it wrote no identity."""
    result = subprocess.run(['ps', '-A', '-o', 'pid=,ppid=,pgid=,tpgid=,sess=,stat=,args='],
                            capture_output=True, text=True, check=False)
    rows = []
    for line in result.stdout.splitlines():
        fields = line.split(None, 6)
        if len(fields) >= 6:
            rows.append({'pid': int(fields[0]), 'ppid': int(fields[1]), 'pgid': int(fields[2]), 'tpgid': int(fields[3]),
                         'sess': fields[4], 'stat': fields[5], 'args': fields[6].strip() if len(fields) > 6 else ''})
    found, parents = [], [top]
    while parents:
        children = [row for row in rows if row['ppid'] in parents]
        found += children
        parents = [row['pid'] for row in children]
    return found


def role(rows, name):
    return next(row for row in rows if row['role'] == name)


def reap(report, session, term=None):
    """Kill the probe's own session and every process group its snapshots recorded; nothing else.

    A killed macOS session leader cannot finish exiting while its terminal holds unread output, so read that
    first when the caller passes the terminal of an attempt that ended early.
    """
    groups = {session} | {row['pgid'] for snap in report['snapshots'] for row in snap['processes'] if row.get('pgid')}
    for group in groups - {os.getpgrp()}:
        try:
            os.killpg(group, signal.SIGKILL)
        except OSError:  # already gone, or a group macOS no longer signals
            pass
    if term is not None:
        term.drain()
    try:
        os.waitpid(session, 0)
    except ChildProcessError:
        pass


def foreground(fd):
    try:
        return os.tcgetpgrp(fd)
    except OSError as error:
        return f'tcgetpgrp failed: {error.strerror}'


class Term:
    def __init__(self, fd):
        self.fd, self.data, self.mark = fd, b'', 0

    def expect(self, pattern):
        rx = re.compile(pattern)
        while True:
            match = rx.search(self.data, self.mark)
            if match:
                self.mark = match.end()
                return match
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                chunk = b''
            if not chunk:
                raise AssertionError(f'terminal closed before {pattern!r}')
            self.data += chunk

    def await_launch_ready(self, ready):
        """Wait for the gate notice or the caller's wrapper-exit marker."""
        announced = b''
        status = re.compile(rb'(?:^|[\r\n])RC-\d+\r?\n')
        while not announced.endswith(b'\n'):
            if status.search(self.data[self.mark:]):
                raise AssertionError('wrapper exited before the launch gate announced readiness')
            readable, _, _ = select.select([self.fd, ready], [], [])
            if self.fd in readable:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError:
                    chunk = b''
                if not chunk:
                    raise AssertionError('terminal closed before the launch gate announced readiness')
                self.data += chunk
                if status.search(self.data[self.mark:]):
                    raise AssertionError('wrapper exited before the launch gate announced readiness')
            if ready in readable:
                announced += os.read(ready, 64)
        assert announced == b'closed\n', f'unexpected launch gate notification: {announced!r}'

    def drain(self):
        try:
            while True:
                chunk = os.read(self.fd, 65536)
                if not chunk:
                    return
                self.data += chunk
        except OSError:
            return

    def send(self, text):
        os.write(self.fd, text.encode())


GATES = []


def open_gate(base):
    """Release the command. The write end stays open (O_RDWR never blocks), so a command that died first cannot hang the probe."""
    fd = os.open(base / 'gate', os.O_RDWR)
    os.write(fd, b'go\n')
    GATES.append(fd)


class Run:
    def __init__(self, executable, base):
        self.executable, self.base = executable, base
        self.repo = base / 'repo'
        subprocess.run(['git', 'init', '-q', str(self.repo)], check=True)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_') and k not in ('PROMPT_COMMAND', 'SHELLOPTS', 'BASHOPTS')}
        self.env.update(GIT_LOCKS_STORE=str(base / 'store.git'), PS1=PROMPT.decode(), HISTFILE='/dev/null', TERM='dumb',
                        GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
                        PATH=str(Path(executable).parent) + os.pathsep + os.environ['PATH'])
        (base / 'command.py').write_text(COMMAND)
        os.mkfifo(base / 'gate')

    def line(self, mode='normal', via='direct'):
        program = 'git locks' if via == 'git' else self.executable
        return f'{program} with --job w --holder alice x.md -- python3 {self.base}/command.py {self.base} {mode} {self.executable}'

    def released(self):
        listing = subprocess.run([self.executable, 'list'], env=self.env, cwd=self.repo, capture_output=True, text=True, check=False)
        return listing.returncode == 0 and listing.stdout == ''

    def finish(self, report, transcript):
        text = transcript.decode(errors='replace')
        report['warning_lines'] = [line.strip() for line in text.splitlines() if WARNING.search(line)]
        report['job_control_lines'] = [line.strip() for line in text.splitlines() if JOB_CONTROL_TEXT.search(line)]
        report['events'] = [json.loads(line) for line in re.findall(r'^\{"event".*\}(?=\s*$)', text, re.MULTILINE)]
        report['command_status'] = [event.get('command_status') for event in report['events'] if 'command_status' in event]
        if (self.base / 'identity').exists():
            report['descendant_survived'] = alive(json.loads((self.base / 'identity').read_text())['child'])
        report['reservation_released'] = self.released()
        report['signals_seen_by_command'] = sorted(p.name for p in self.base.glob('signal-*'))
        report['transcript'] = text
        return report


OWNER = 'python3 -c ' + shlex.quote('import os; print("OWNER" + "-" + ("FG" if os.tcgetpgrp(0) == os.getpgrp() else "BG"))')


def failed_launch(run, report, term, shell, fd, line, *, pause=True):
    """The launch hands the terminal to a child whose exec then fails (git-stunts/locks#266).

    The wrapper runs inside `bash -c`, a caller without job control, so nothing but the wrapper can give the terminal
    back: a job-control shell would take it back itself when its job ends. The same `bash -c` then reports whether its
    group owns the terminal. Under the preview layout, the test hooks' launch gate holds the launching child after the
    handoff, so a snapshot shows that child leading the foreground group before its exec fails.
    """
    line = line.split(' -- ', 1)[0] + f' -- {run.base}/no-such-command'
    gated = pause and LAYOUT['roles'] == ('command', 'wrapper')
    if gated:
        gate = run.base / 'launch'
        readiness = run.base / 'launch.ready'
        os.mkfifo(gate)
        os.mkfifo(readiness)
        writer = os.open(gate, os.O_RDWR)  # never blocks; the wrapper's open of the gate for reading then succeeds
        GATES.append(writer)
        ready = os.open(readiness, os.O_RDWR)  # keep the wait selectable even before a writer arrives
        GATES.append(ready)
        line = f'GIT_LOCKS_TEST_HOOKS=1 GIT_LOCKS_PAUSE_IN_LAUNCH={gate} {line}'
    # A failed exec may leave its last diagnostic without a line ending.
    status = r'''printf '\nRC-%s\n' "$?"'''
    term.send('bash --norc --noprofile -c ' + shlex.quote(f'{line}; {status}; {OWNER}') + '\n')
    if gated:
        term.await_launch_ready(ready)
        rows = descendants(shell)
        holder = foreground(fd)
        leader = next((row for row in rows if row['pid'] == holder), None)
        parent = next((row for row in rows if leader and row['pid'] == leader['ppid']), None)
        report['snapshots'].append({'moment': 'launch gate closed', 'terminal_foreground': holder, 'shell': shell,
                                    'processes': rows})
        report['launching_child_held_terminal'] = bool(
            leader and parent and leader['pgid'] == holder and parent['pgid'] != holder and ' with ' in parent['args'])
        os.write(writer, b'g')
    report['exit_status'] = int(term.expect(rb'RC-(\d+)\r?\n').group(1))
    report['caller_owns_terminal_after'] = term.expect(rb'OWNER-(FG|BG)').group(1) == b'FG'
    term.expect(PROMPT)
    term.send('echo OWN-$((6*7))\n')
    term.expect(rb'OWN-42')
    report['shell_owns_terminal_after'] = foreground(fd) == shell


def interactive(run, condition):
    """An interactive job-control Bash on its own pty."""
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(run.repo)
        os.execvpe('bash', ['bash', '--norc', '--noprofile', '--noediting', '-i'], run.env)
    term = Term(fd)
    report = {'condition': condition, 'snapshots': []}

    def snap(moment):
        rows = lineage(run.base, pid)
        report['snapshots'].append({'moment': moment, 'terminal_foreground': foreground(fd), 'shell': pid, 'processes': rows})
        return rows

    try:
        term.expect(PROMPT)
        term.send('set -b\n')
        term.expect(PROMPT)
        via = 'git' if condition.endswith('via git') else 'direct'
        line = run.line('lose' if condition == 'foreground lost' else 'normal', via)
        if condition == 'redirected stdin':
            (run.base / 'input').write_text('from-file\n')
            line += f' < {run.base}/input'
        if condition == 'background then fg':
            line += ' &'
        if condition in ('failed launch', 'failed launch ungated'):
            failed_launch(run, report, term, pid, fd, line, pause=condition == 'failed launch')
            term.send('exit\n')
            term.drain()
            os.waitpid(pid, 0)
            return run.finish(report, term.data)
        term.send(line + '\n')
        if condition == 'background then fg':
            term.expect(PROMPT)  # the shell prompts at once for a background job
        if term.expect(rb'COMMAND-READY|' + PROMPT).group(0) != b'COMMAND-READY':
            raise AssertionError('the shell prompted again before the command started')
        rows = snap('command ready')
        if condition.startswith('interrupt'):
            term.send('\x03')
        elif condition == 'terminate':
            os.kill(role(rows, 'wrapper')['pid'], signal.SIGTERM)
        elif condition == 'ctrl-z then fg':
            term.send('\x1a')
            term.expect(rb'\[1\]\+ +Stopped +' + re.escape(line.encode()[:20]))
            term.expect(PROMPT)
            snap('shell prompt after stop')
            term.send('echo ALIVE-$((2+3))\n')
            term.expect(rb'ALIVE-5')
            term.expect(PROMPT)
            snap('shell prompt while stopped')
            term.send('fg\n')
            open_gate(run.base)
            term.send('resumed\n')
            term.expect(rb'COMMAND-INPUT:resumed')
        elif condition == 'background then fg':
            open_gate(run.base)
            # The background command's terminal read stops it with SIGTTIN; the wrapper then stops itself.
            term.expect(rb'\[1\]\+ +Stopped')
            snap('stopped in background')
            term.send('fg\n')
            term.send('foregrounded\n')
            term.expect(rb'COMMAND-INPUT:foregrounded')
        else:
            open_gate(run.base)
            if condition != 'redirected stdin':
                term.send('typed\n')
            term.expect(rb'COMMAND-INPUT:')
        term.expect(PROMPT)
        term.send('echo RC-$?\n')
        report['exit_status'] = int(term.expect(rb'RC-(\d+)').group(1))
        term.expect(PROMPT)
        term.send('echo OWN-$((6*7))\n')
        term.expect(rb'OWN-42')
        report['shell_owns_terminal_after'] = foreground(fd) == pid
        term.send('exit\n')
        term.drain()
        os.waitpid(pid, 0)
        return run.finish(report, term.data)
    except Exception as error:  # noqa: BLE001 - any probe fault is recorded in the report, which is still written
        report['error'] = repr(error)
        return run.finish(report, term.data)
    finally:
        reap(report, pid)
        os.close(fd)


def job_control_script(run, condition):
    """A non-interactive Bash script with `set -m`, on its own pty, in the terminal's foreground."""
    exported = 'export SHELLOPTS; ' if condition.endswith('exporting SHELLOPTS') else ''
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(run.repo)
        os.execvpe('bash', ['bash', '--norc', '--noprofile', '-c', f'set -m; {exported}{run.line()}; echo RC-$?'], run.env)
    term = Term(fd)
    report = {'condition': condition, 'snapshots': []}
    try:
        term.expect(rb'COMMAND-READY')
        report['snapshots'].append({'moment': 'command ready', 'terminal_foreground': foreground(fd), 'shell': pid,
                                    'processes': lineage(run.base, pid)})
        open_gate(run.base)
        term.send('typed\n')
        report['exit_status'] = int(term.expect(rb'RC-(\d+)').group(1))
        report['command_read_terminal'] = b'COMMAND-INPUT:typed' in term.data
        term.drain()
        os.waitpid(pid, 0)
        return run.finish(report, term.data)
    except Exception as error:  # noqa: BLE001 - any probe fault is recorded in the report, which is still written
        report['error'] = repr(error)
        return run.finish(report, term.data)
    finally:
        reap(report, pid)
        os.close(fd)


def no_terminal(run, condition):
    """A new session with no controlling terminal and piped standard streams."""
    process = subprocess.Popen(['bash', '--norc', '--noprofile', '-c', 'exec ' + run.line()], env=run.env, cwd=run.repo,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    report = {'condition': condition, 'snapshots': []}
    try:
        assert process.stdout.readline() == b'COMMAND-READY\n'
        report['snapshots'].append({'moment': 'command ready', 'terminal_foreground': None, 'shell': process.pid,
                                    'processes': lineage(run.base, process.pid)})
        open_gate(run.base)
        out, err = process.communicate(b'piped\n')
        report['exit_status'] = process.returncode
        return run.finish(report, out + err)
    finally:
        reap(report, process.pid)
        process.wait()


CONDITIONS = {
    'foreground': interactive,
    'foreground via git': interactive,
    'foreground lost': interactive,
    'interrupt': interactive,
    'interrupt via git': interactive,
    'terminate': interactive,
    'background then fg': interactive,
    'redirected stdin': interactive,
    'ctrl-z then fg': interactive,
    'failed launch': interactive,
    'failed launch ungated': interactive,
    'no controlling terminal': no_terminal,
    'job-control script': job_control_script,
    'job-control script exporting SHELLOPTS': job_control_script,
}
SUMMARY = ('exit_status', 'command_status', 'warning_lines', 'descendant_survived', 'reservation_released',
           'signals_seen_by_command', 'shell_owns_terminal_after', 'command_read_terminal', 'launching_child_held_terminal',
           'caller_owns_terminal_after', 'error')


def scrub(value, replacements):
    """Replace machine-local paths, then shorten each process's argv (after, so no truncated path survives)."""
    text = json.dumps(value)
    for old, new in replacements:
        text = text.replace(json.dumps(old)[1:-1], new)
    value = json.loads(text)
    for snap in value.get('snapshots', []) if isinstance(value, dict) else []:
        for row in snap['processes']:
            row['args'] = row.get('args', '')[:120]
    return value


def describe(executable):
    def first(*args):
        result = subprocess.run(args, capture_output=True, text=True, check=False)
        return (result.stdout or result.stderr).strip().splitlines()[0] if (result.stdout or result.stderr).strip() else ''
    header = {'platform': platform.platform(), 'system': platform.system(), 'kernel': platform.release(),
              'bash_on_path': first('bash', '--version'), 'env_bash': first('/usr/bin/env', 'bash', '--version'),
              'executable': executable, 'executable_sha256': hashlib.sha256(Path(executable).read_bytes()).hexdigest(),
              'version': first(executable, 'version'),
              'has_supervisor': b'git-locks-supervisor' in Path(executable).read_bytes()}
    if platform.system() == 'Darwin':
        header['macos'] = ' '.join(first('sw_vers', flag) for flag in ('-productVersion', '-buildVersion'))
    return header


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--executable', default=str(ROOT / 'bin/git-locks'))
    parser.add_argument('--out', default=str(ROOT.parent / 'artifacts' / 'child-setpgid'))
    parser.add_argument('--label', default='docker')
    parser.add_argument('--repeat', type=int, default=1)
    # bash: the Bash wrapper's supervisor and command shell sit between the command and the wrapper.
    # preview: the Rust preview (git-stunts/locks#266) is the command's parent.
    parser.add_argument('--layout', choices=('bash', 'preview'), default='bash')
    parser.add_argument('conditions', nargs='*')
    args = parser.parse_args()
    if args.layout == 'preview':
        LAYOUT['roles'] = ('command', 'wrapper')
    executable = os.path.abspath(args.executable)
    header = describe(executable)
    header['layout'] = args.layout
    if args.layout == 'preview':
        # The executable is then a router; record every file beside it, the preview binary included.
        header['beside_executable_sha256'] = {
            path.name: hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(Path(executable).parent.iterdir()) if path.is_file()}
    # `git locks` runs the first `git-locks` on PATH; the probe puts the executable's directory first.
    resolved = shutil.which('git-locks', path=str(Path(executable).parent) + os.pathsep + os.environ['PATH'])
    header['git_locks_on_path'] = resolved
    print(json.dumps(header), flush=True)
    results = []
    for condition in args.conditions or list(CONDITIONS):
        if not args.conditions and condition == 'failed launch ungated':
            continue  # The original 13-condition study is the default on both layouts.
        if condition.endswith('via git') and (resolved is None or os.path.realpath(resolved) != os.path.realpath(executable)):
            results.append({'condition': condition, 'skipped': 'git locks would not run this executable; name it git-locks'})
            print(condition, 'skipped: git locks would not run this executable', flush=True)
            continue
        for attempt in range(args.repeat):
            with tempfile.TemporaryDirectory(prefix='locks-139-') as tmp:
                base = Path(tmp).resolve()
                run = Run(executable, base)
                try:
                    result = CONDITIONS[condition](run, condition)
                finally:
                    while GATES:
                        os.close(GATES.pop())
                result['attempt'] = attempt
                result = scrub(result, [(str(base), '<run>'), (str(Path.home()), '~'), (str(ROOT), '<repo>')])
            if attempt and not result.get('warning_lines') and not result.get('error'):
                result.pop('transcript', None)  # keep one transcript per condition, plus every anomalous one
            results.append(result)
            print(condition, attempt, json.dumps({key: result.get(key) for key in SUMMARY}), flush=True)
    header = scrub(header, [(str(Path.home()), '~'), (str(ROOT), '<repo>')])
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / f'{args.label}-report.json').write_text(json.dumps({'header': header, 'results': results}, indent=2) + '\n')
    warnings = sum(bool(result.get('warning_lines')) for result in results)
    print(f'{len(results)} attempts; {warnings} printed the child setpgid warning', flush=True)


if __name__ == '__main__':
    main()
