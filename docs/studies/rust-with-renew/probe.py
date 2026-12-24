#!/usr/bin/env python3
"""Probe the Rust preview's `with --renew` stop-on-loss with a foreground child on a terminal (git-stunts/locks#78).

Reuses the terminal harness of the child setpgid probe (`docs/studies/child-setpgid/probe.py`, as #266 used it): each
attempt runs in a pseudo-terminal session this probe creates, with its own temporary repository, store and test
clock, and removes them afterwards. It never touches another terminal. Every wait is an event: a marker read from the
terminal, or process exit. Time passes only when the probe rewrites the `GIT_LOCKS_CLOCK` file.

In each attempt the wrapper runs `with --renew --ttl 3`, so a renewal cycle falls due one clock second after
admission. The command takes the terminal's foreground and blocks reading it. The probe then releases the job
administratively with the Bash reference and moves the clock one second: the cycle finds the job missing, and the
wrapper must stop the command's group with TERM, print `lost` with reason `missing` and the command's status 143,
exit 125, and leave the terminal with its caller.

The two `tostop` conditions (git-stunts/locks#299) set `stty tostop`, suspend the running job with Ctrl-Z and resume it
with `fg` before the failing cycle. In one the reservation is gone; in the other another client's ref lock makes the
renewal fail, and its error line must wait until the command has been told to stop. A wrapper that writes to the
terminal before that is itself stopped by SIGTTOU while the command keeps running.

Docker (Linux evidence): run it through `scripts/docker-run.py` with a statically linked binary.
Native (macOS evidence):
  python3 docs/studies/rust-with-renew/probe.py --executable PATH/git-locks-preview --out DIR [--repeat N]
"""
import argparse
import hashlib
import json
import os
import pty
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'child-setpgid'))
import probe as base  # the #139/#266 terminal harness, importable after the sys.path insert

ROOT = base.ROOT
FAILED_RENEWAL = 'tostop, Ctrl-Z, fg, failed renewal'
TOSTOP = ('tostop, Ctrl-Z, fg, reservation lost', FAILED_RENEWAL)
CONDITIONS = ('foreground, interactive Bash', 'caller without job control', *TOSTOP)
START = 1_000_000
COMMAND = '''import json, os, signal, subprocess, sys
from pathlib import Path
run = Path(sys.argv[1])
def caught(signum, _):
    (run / f'signal-{signum}').touch()
    if (run / 'hold').exists():
        print('COMMAND-TERM', flush=True)
        (run / 'hold').read_text()  # a FIFO: end once the probe has removed the competing lock
    sys.exit(128 + signum)
signal.signal(signal.SIGINT, caught)
signal.signal(signal.SIGTERM, caught)
child = subprocess.Popen(['sleep', '300'])
(run / 'identity').write_text(json.dumps({'pid': os.getpid(), 'pgrp': os.getpgrp(), 'child': child.pid}))
owner = 'FG' if os.tcgetpgrp(0) == os.getpgrp() else 'BG'
print('COMMAND-READY-' + owner, flush=True)
line = sys.stdin.readline()
print('COMMAND-INPUT:' + line.strip(), flush=True)
sys.exit(17)
'''


class Run:
    """One attempt's repository, store, test clock and environment."""

    def __init__(self, executable, run):
        self.executable, self.base = executable, run
        self.repo = run / 'repo'
        subprocess.run(['git', 'init', '-q', str(self.repo)], check=True)
        self.clock = run / 'clock'
        self.clock.write_text(f'{START}\n')
        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith('GIT_') and k not in ('PROMPT_COMMAND', 'SHELLOPTS', 'BASHOPTS')}
        self.env.update(GIT_LOCKS_STORE=str(run / 'store.git'), GIT_LOCKS_TEST_HOOKS='1',
                        GIT_LOCKS_CLOCK=str(self.clock), PS1=base.PROMPT.decode(), HISTFILE='/dev/null',
                        TERM='dumb', GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull)
        (run / 'command.py').write_text(COMMAND)

    def line(self):
        return (f'{self.executable} with --renew --ttl 3 --job w --holder alice x.md -- '
                f'python3 {self.base}/command.py {self.base}')

    def reference(self, *args):
        return subprocess.run(['bash', str(ROOT / 'bin/git-locks'), *args], env=self.env, cwd=self.repo,
                              capture_output=True, text=True, check=False)

    def set_clock(self, value):
        staged = self.base / 'clock.next'
        staged.write_text(f'{value}\n')
        os.rename(staged, self.clock)


def suspend_and_resume(run, term, report, shell, fd):
    """Ctrl-Z to the shell's prompt, then fg until the command's group owns the terminal again."""
    term.send('\x1a')
    term.expect(rb'\[1\]\+ +Stopped')
    term.expect(base.PROMPT)
    report['shell_held_terminal_while_stopped'] = base.foreground(fd) == shell
    term.send('fg\n')
    group = json.loads((run.base / 'identity').read_text())['pgrp']
    while base.foreground(fd) != group:
        if base.PROMPT in term.data[term.mark:]:
            raise AssertionError('the shell prompted again instead of resuming the command')
        os.sched_yield()
    report['command_held_terminal_after_fg'] = True


def attempt(run, condition):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(run.repo)
        os.execvpe('bash', ['bash', '--norc', '--noprofile', '--noediting', '-i'], run.env)
    term = base.Term(fd)
    report = {'condition': condition, 'snapshots': []}
    try:
        term.expect(base.PROMPT)
        if condition in TOSTOP:
            term.send('set -b; stty tostop; stty -a | grep -c -- " tostop"\n')
            term.expect(rb'\n1\r?\n')
            term.expect(base.PROMPT)
        if condition == 'caller without job control':
            # A `bash -c` caller has no job control: only the wrapper can give it the terminal back.
            term.send('bash --norc --noprofile -c ' + shlex.quote(f'{run.line()}; echo RC-$?; {base.OWNER}') + '\n')
        else:
            term.send(run.line() + '\n')
        ready = term.expect(rb'COMMAND-READY-(FG|BG)|' + base.PROMPT)
        if ready.group(0) == base.PROMPT:
            raise AssertionError('the shell prompted again before the command started')
        report['command_held_terminal'] = ready.group(1) == b'FG'
        report['snapshots'].append({'moment': 'command ready', 'terminal_foreground': base.foreground(fd),
                                    'shell': pid, 'processes': base.lineage(run.base, pid)})
        if condition in TOSTOP:
            suspend_and_resume(run, term, report, pid, fd)
        if condition == FAILED_RENEWAL:
            lock = run.base / 'store.git/refs/locks/state.lock'
            lock.touch()
            os.mkfifo(run.base / 'hold')
        else:
            released = run.reference('release', '--job', 'w')
            report['administrative_release'] = {'status': released.returncode, 'stdout': released.stdout.strip()}
        # One interval of the test clock: the cycle that falls due finds the job missing.
        run.set_clock(START + 1)
        if condition == FAILED_RENEWAL:
            before = term.mark
            if term.expect(rb'COMMAND-TERM|\[1\]\+ +Stopped').group(0) != b'COMMAND-TERM':
                raise AssertionError('the wrapper stopped itself before it told the command to stop')
            report['error_before_term'] = b'"event":"error"' in term.data[before:term.mark]
            lock.unlink()
            (run.base / 'hold').write_text('go\n')
            term.expect(rb'\{"event":"with-failed"[^\n]*\}')
        elif term.expect(rb'\{"event":"lost"[^\n]*\}|\[1\]\+ +Stopped').group(0).startswith(b'['):
            raise AssertionError('the wrapper stopped itself before it reported the loss')
        if condition == 'caller without job control':
            report['exit_status'] = int(term.expect(rb'RC-(\d+)').group(1))
            report['caller_owns_terminal_after'] = term.expect(rb'OWNER-(FG|BG)').group(1) == b'FG'
            term.expect(base.PROMPT)
        else:
            term.expect(base.PROMPT)
            term.send('echo RC-$?\n')
            report['exit_status'] = int(term.expect(rb'RC-(\d+)').group(1))
            term.expect(base.PROMPT)
        term.send('echo OWN-$((6*7))\n')
        term.expect(rb'OWN-42')
        report['shell_owns_terminal_after'] = base.foreground(fd) == pid
        term.send('exit\n')
        term.drain()
        os.waitpid(pid, 0)
    except Exception as error:  # noqa: BLE001 - recorded in the report; the attempt fails
        report['error'] = repr(error)
    finally:
        base.reap(report, pid, term if 'error' in report else None)
        os.close(fd)
    text = term.data.decode(errors='replace')
    report['events'] = [json.loads(line) for line in base.re.findall(r'^\{"event".*\}(?=\s*$)', text, base.re.M)]
    report['command_read_input'] = 'COMMAND-INPUT:' in text
    if (run.base / 'identity').exists():
        report['descendant_survived'] = base.alive(json.loads((run.base / 'identity').read_text())['child'])
    listing = run.reference('list')
    report['store_empty_after'] = listing.returncode == 0 and listing.stdout == ''
    report['signals_seen_by_command'] = sorted(p.name for p in run.base.glob('signal-*'))
    report['transcript'] = text
    return report


def resumed(report):
    return report.get('shell_held_terminal_while_stopped') is True and report.get('command_held_terminal_after_fg') is True


def failed_renewal_verdict(report):
    """Whether a renewal that failed operationally stopped the command before anything reached the terminal."""
    events = [event.get('event') for event in report.get('events', [])]
    failed = [event for event in report.get('events', []) if event.get('event') == 'with-failed']
    return {
        'no error': 'error' not in report,
        'command held the terminal': report.get('command_held_terminal') is True,
        'suspended to the shell and resumed': resumed(report),
        'command got TERM and read nothing': report.get('signals_seen_by_command') == ['signal-15']
        and not report.get('command_read_input'),
        'error line only after TERM': report.get('error_before_term') is False and events.count('error') == 1,
        'with-failed, reason renewal': len(failed) == 1 and failed[0].get('reason') == 'renewal',
        'exit 125': report.get('exit_status') == 125,
        'descendant ended': report.get('descendant_survived') is False,
        'store empty': report.get('store_empty_after') is True,
        'shell holds the terminal after': report.get('shell_owns_terminal_after') is True,
    }


def verdict(report):
    """Whether the attempt shows the documented stop-on-loss on a terminal."""
    if report['condition'] == FAILED_RENEWAL:
        return failed_renewal_verdict(report)
    lost = [event for event in report.get('events', []) if event.get('event') == 'lost']
    checks = {
        'no error': 'error' not in report,
        'command held the terminal': report.get('command_held_terminal') is True,
        'administrative release succeeded': report.get('administrative_release', {}).get('status') == 0,
        'one lost line, reason missing, command_status 143': len(lost) == 1 and lost[0].get('reason') == 'missing'
        and lost[0].get('job') == 'w' and lost[0].get('command_status') == 143,
        'no released or with-failed line': not any(e.get('event') in ('released', 'with-failed')
                                                   for e in report.get('events', [])),
        'exit 125': report.get('exit_status') == 125,
        'command got TERM and read nothing': report.get('signals_seen_by_command') == ['signal-15']
        and not report.get('command_read_input'),
        'descendant ended': report.get('descendant_survived') is False,
        'store empty': report.get('store_empty_after') is True,
        'shell holds the terminal after': report.get('shell_owns_terminal_after') is True,
    }
    if report['condition'] in TOSTOP:
        checks['suspended to the shell and resumed'] = resumed(report)
    if report['condition'] == 'caller without job control':
        checks['caller holds the terminal after'] = report.get('caller_owns_terminal_after') is True
    return checks




def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--executable', required=True, help='the natively built git-locks-preview')
    parser.add_argument('--out', required=True)
    parser.add_argument('--label', default='native-renew')
    parser.add_argument('--repeat', type=int, default=3)
    parser.add_argument('--commit', help='the commit the executable was built from (default: this checkout)')
    args = parser.parse_args()
    base.LAYOUT['roles'] = ('command', 'wrapper')
    executable = os.path.abspath(args.executable)
    header = base.describe(executable)
    header['commit'] = args.commit or subprocess.run(['git', '-C', str(ROOT), 'rev-parse', 'HEAD'], capture_output=True, text=True,
                                      check=True).stdout.strip()
    header['reference_sha256'] = hashlib.sha256((ROOT / 'bin/git-locks').read_bytes()).hexdigest()
    print(json.dumps(header), flush=True)
    results = []
    for condition in CONDITIONS:
        for number in range(args.repeat):
            with tempfile.TemporaryDirectory(prefix='locks-78-') as tmp:
                run_dir = Path(tmp).resolve()
                result = attempt(Run(executable, run_dir), condition)
                result['attempt'] = number
                result['checks'] = verdict(result)
                result = base.scrub(result, [(str(run_dir), '<run>'), (str(Path(executable).parent), '<candidate>'),
                                             (str(Path.home()), '~'), (str(ROOT), '<repo>')])
            if number and all(result['checks'].values()):
                result.pop('transcript', None)  # one transcript per condition, plus every failing one
            results.append(result)
            print(condition, number, json.dumps(result['checks']), flush=True)
    header = base.scrub(header, [(str(Path(executable).parent), '<candidate>'), (str(Path.home()), '~'),
                                 (str(ROOT), '<repo>')])
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / f'{args.label}-report.json').write_text(json.dumps({'header': header, 'results': results}, indent=2) + '\n')
    failed = sum(not all(result['checks'].values()) for result in results)
    print(f'{len(results)} attempts; {failed} failed', flush=True)
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    main()
