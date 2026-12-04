#!/usr/bin/env python3
"""The test-controlled clock and blocking gate readiness.

No case here reads the wall clock, sleeps, or bounds anything by elapsed real
time. Each case synchronizes on events only: a readiness line the CLI writes to
a FIFO (the gate's `<file>.ready`, or `<clock>.ready` when the CLI waits for the
clock), the clock file the test rewrites, and process exit. A regression that
stops the CLI from announcing makes the case fail when the process exits first;
one that leaves it blocked is ended by the test runner's job limit, not by a deadline
in the case.
"""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import queue
import signal
import tempfile
import threading

import jsonschema

from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE
BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
T = 1000  # a fixed epoch: nothing here depends on the host's clock
failures = []
checks = 0
started = []  # every CLI process of the current case, so a failed case cannot leave one paused
# A runner that started this file with SIGINT ignored would pass that to the CLI, which cannot
# then trap it; a handled disposition resets to the default in each child.
signal.signal(signal.SIGINT, signal.default_int_handler)


def lines(text):
    """Parse and validate JSON Lines; a line that does not parse fails with the whole text."""
    try:
        rows = [json.loads(line) for line in text.splitlines()]
    except json.JSONDecodeError as error:
        raise AssertionError(f'not JSON Lines ({error}): {text!r}') from None
    for row in rows:
        VALIDATOR.validate(row)
    return rows


def set_clock(clock, value):
    """Replace the clock file in one rename so the CLI never reads a partial write."""
    staged = clock.with_name(clock.name + '.next')
    staged.write_text(f'{value}\n')
    os.replace(staged, clock)


class Run:
    """A CLI process whose exit is an event, so a readiness read cannot outlive it."""

    def __init__(self, env, *args):
        self.process = subprocess.Popen([CLI, *args], env=env, text=True, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        started.append(self.process)
        self.events = queue.Queue()
        self.result = None
        threading.Thread(target=self._drain, daemon=True).start()

    def _drain(self):
        stdout, stderr = self.process.communicate()
        self.result = subprocess.CompletedProcess(self.process.args, self.process.returncode, stdout, stderr)
        self.events.put(('exit', None))

    def ready(self, fifo):
        """Block until the CLI writes one readiness line to fifo; fail if it exits first."""
        def read():
            with open(fifo, encoding='utf-8') as stream:
                self.events.put(('ready', stream.read()))
        threading.Thread(target=read, daemon=True).start()
        kind, line = self.events.get()
        assert kind == 'ready', f'exited {self.result.returncode} before writing {fifo.name}: {self.result.stderr!r}'
        return line

    def finish(self):
        while self.events.get()[0] != 'exit':
            pass
        return self.result


def run(env, *args):
    return Run(env, *args).finish()


def fixture(base):
    base.mkdir(parents=True, exist_ok=True)
    clock = base / 'clock'
    set_clock(clock, T)
    os.mkfifo(base / 'clock.ready')
    scratch = base / 'tmp'  # a signalled CLI can leave its temporary files here, never in the caller's TMPDIR
    scratch.mkdir()
    env = dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_CLOCK=str(clock),
               TMPDIR=str(scratch))
    return env, clock


def hold(env, job='holder', path='x.md'):
    result = run(env, 'claim', '--job', job, '--holder', 'alice', '--ttl', '1000', path)
    assert result.returncode == 0, result
    return lines(result.stdout)[0]


def snapshots(trace):
    return sum(1 for line in trace.read_text().splitlines() if line.startswith('snapshot '))


def state(env):
    return subprocess.run(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse', 'refs/locks/state'],
                          text=True, capture_output=True, check=True).stdout


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-test-clock-') as tmp:
            body(Path(tmp))
        checks += 1
        print('PASS', label, flush=True)
    except Exception as error:
        failures.append(label)
        print('FAIL', label, repr(error), flush=True)
    finally:
        for process in started:  # a failed case may leave a CLI paused at a gate or on the clock
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
        started.clear()


def lease_time(base):
    env, clock = fixture(base)
    record = hold(env)
    assert record['claimed'] == T and record['expires'] == T + 1000, record
    set_clock(clock, T + 1000)
    assert run(env, 'check', 'x.md').returncode == 0, 'the lease clock did not follow the clock file'


case('every read of the current time uses the clock file', lease_time)


def wait_deadline(base):
    env, clock = fixture(base)
    hold(env)
    trace = base / 'trace'
    marker = base / 'ran'
    waiter = Run(dict(env, GIT_LOCKS_TRACE=str(trace)), 'with', '--job', 'waiter', '--holder', 'bob', '--ttl', '5',
                 '--wait', '10', 'x.md', '--', 'touch', str(marker))
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n', 'the first retry must wait for one clock second'
    set_clock(clock, T + 11)  # past the deadline, and past ten retry intervals at once
    result = waiter.finish()
    assert result.returncode == 1 and not result.stdout, result
    assert lines(result.stderr)[-1]['event'] == 'refused', result.stderr
    assert not marker.exists(), 'the command ran without admission'
    assert snapshots(trace) == 2, f'expected one attempt at T and one at T+11, got {snapshots(trace)} reads'


case('with --wait 10 refuses on its deadline once the clock passes T+10', wait_deadline)


def retry_interval(base):
    env, clock = fixture(base)
    trace = base / 'trace'
    traced = dict(env, GIT_LOCKS_TRACE=str(trace))
    result = run(traced, 'with', '--job', 'baseline', '--holder', 'bob', '--ttl', '5', 'y.md', '--', 'true')
    assert result.returncode == 0, result
    admitted = snapshots(trace)
    trace.unlink()
    hold(env)
    waiter = Run(traced, 'with', '--job', 'waiter', '--holder', 'bob', '--ttl', '5', '--wait', '10', 'x.md', '--', 'true')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, T + 1)
    assert waiter.ready(base / 'clock.ready') == f'{T + 2}\n', 'one interval must allow exactly one retry'
    released = run(env, 'release', '--job', 'holder')
    assert released.returncode == 0, released
    set_clock(clock, T + 2)
    result = waiter.finish()
    assert result.returncode == 0, result
    rows = lines(result.stderr)
    assert rows[0]['claimed'] == T + 2 and rows[0]['expires'] == T + 7, rows
    assert snapshots(trace) == admitted + 2, f'expected two refused attempts, got {snapshots(trace) - admitted}'


case('each clock second of a with --wait allows exactly one retry', retry_interval)


def backwards(base, command):
    env, clock = fixture(base)
    if command == 'with':
        hold(env)
        args = ('with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'true')
        free = ('release', '--job', 'holder')
    else:
        assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
        assert run(env, 'sem', 'acquire', 's', '--job', 'holder', '--holder', 'alice', '--ttl', '1000').returncode == 0
        args = ('sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob', '--wait', '10')
        free = ('sem', 'release', 's', '--job', 'holder')
    waiter = Run(env, *args)
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    assert run(env, *free).returncode == 0  # the next attempt would be admitted: the step back must stop it first
    before = state(env)
    set_clock(clock, T - 1)
    result = waiter.finish()
    assert result.returncode == 2 and not result.stdout, result
    row = lines(result.stderr)[-1]
    assert row['reason'] == 'clock' and row['detail'] == 'test clock moved backwards while waiting', row
    assert state(env) == before, 'the waiter published after the clock moved backwards'


for command in ('with', 'sem'):
    case(f'a test clock moved backwards during a {command} wait is a clock error before the next attempt',
         lambda base, c=command: backwards(base, c))


def unreadable_during_wait(base):
    env, clock = fixture(base)
    hold(env)
    waiter = Run(env, 'with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'true')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, 'soon')
    result = waiter.finish()
    assert result.returncode == 2, result
    row = lines(result.stderr)[-1]
    assert row['reason'] == 'clock' and 'GIT_LOCKS_CLOCK' in row['detail'], row


case('a clock file that stops holding an epoch during a wait exits 2', unreadable_during_wait)


def signalled(base, number, status):
    env, _ = fixture(base)
    hold(env)
    before = state(env)
    marker = base / 'ran'
    waiter = Run(env, 'with', '--job', 'waiter', '--holder', 'bob', '--wait', '10', 'x.md', '--', 'touch', str(marker))
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    os.kill(waiter.process.pid, number)  # the wrapper is now waiting on the clock, which never moves
    result = waiter.finish()
    assert result.returncode == status and not result.stdout, result
    assert state(env) == before, 'the interrupted waiter published'
    assert not marker.exists(), 'the command ran without admission'
    assert run(env, 'show', '--job', 'waiter').returncode == 1, 'the waiter holds a reservation'


case('INT ends a with waiting on the test clock with 130 and nothing published',
     lambda base: signalled(base, signal.SIGINT, 130))
case('TERM ends a with waiting on the test clock with 143 and nothing published',
     lambda base: signalled(base, signal.SIGTERM, 143))


def sem_terminated(base):
    env, _ = fixture(base)
    assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
    assert run(env, 'sem', 'acquire', 's', '--job', 'holder', '--holder', 'alice', '--ttl', '1000').returncode == 0
    before = state(env)
    waiter = Run(env, 'sem', 'acquire', 's', '--job', 'waiter', '--holder', 'bob', '--wait', '10')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    os.kill(waiter.process.pid, signal.SIGTERM)  # sem acquire installs no handler: the default action ends it
    result = waiter.finish()
    assert result.returncode == -signal.SIGTERM and not result.stdout, result
    assert state(env) == before, 'the terminated waiter published'


case('TERM ends a sem acquire --wait waiting on the test clock with nothing published', sem_terminated)


def semaphore_wait(base):
    env, clock = fixture(base)
    assert run(env, 'sem', 'create', 's', '--capacity', '1').returncode == 0
    held = run(env, 'sem', 'acquire', 's', '--job', 'a', '--holder', 'alice', '--ttl', '1000')
    assert held.returncode == 0, held
    waiter = Run(env, 'sem', 'acquire', 's', '--job', 'b', '--holder', 'bob', '--wait', '5')
    assert waiter.ready(base / 'clock.ready') == f'{T + 1}\n'
    set_clock(clock, T + 6)
    result = waiter.finish()
    assert result.returncode == 1 and not result.stdout, result
    assert lines(result.stderr)[-1]['event'] == 'refused', result.stderr


case('sem acquire --wait refuses on its deadline once the clock passes it', semaphore_wait)


def fifo_gate(base, name):
    env, _ = fixture(base)
    hold(env, 'other', 'other.md')
    gate = base / 'gate'
    os.mkfifo(base / 'gate.ready')
    paused = Run(dict(env, **{name: str(gate)}), 'claim', '--job', 'gated', '--holder', 'bob', 'gated.md')
    assert paused.ready(base / 'gate.ready') == 'ready\n', 'the gate must write one readiness line'
    assert (base / 'gate.ready').is_fifo(), 'the gate replaced the FIFO'
    # A FIFO gate has no real-time cap, so the claim stays paused however long this check takes.
    assert run(env, 'check', 'gated.md').returncode == 0, 'the paused claim published before its gate opened'
    gate.touch()
    result = paused.finish()
    assert result.returncode == 0, result
    assert lines(result.stdout)[0]['job'] == 'gated'
    assert run(env, 'check', 'gated.md').returncode == 1


for hook in ('GIT_LOCKS_PAUSE_BEFORE_COMMIT', 'GIT_LOCKS_PAUSE_AFTER_READ'):
    case(f'{hook} writes one readiness line to a FIFO and waits for the gate',
         lambda base, h=hook: fifo_gate(base, h))


# Stands in for sleep(1) on the CLI's PATH: each pause passes at once and is counted, and the
# 1000th is announced on a FIFO. The gate's real-time cap is a count of pauses, so this shows it
# without any wall clock.
FAKE_SLEEP = '''#!/usr/bin/env bash
count=0
[[ ! -s "${FAKE_SLEEP_COUNT}" ]] || read -r count <"${FAKE_SLEEP_COUNT}"
count=$((count + 1))
printf '%s\\n' "${count}" >"${FAKE_SLEEP_COUNT}"
((count != 1000)) || printf 'spun\\n' >"${FAKE_SLEEP_SPUN}"
'''


def instant_pauses(base, env):
    shim = base / 'shim'
    shim.mkdir()
    (shim / 'sleep').write_text(FAKE_SLEEP)
    (shim / 'sleep').chmod(0o755)
    return dict(env, PATH=f'{shim}{os.pathsep}{env["PATH"]}', FAKE_SLEEP_COUNT=str(base / 'pauses'),
                FAKE_SLEEP_SPUN=str(base / 'spun'))


def gate_cap(base, fifo):
    env, _ = fixture(base)
    hold(env, 'other', 'other.md')
    gate = base / 'gate'
    os.mkfifo(base / 'spun')
    if fifo:
        os.mkfifo(base / 'gate.ready')
    paused = Run(dict(instant_pauses(base, env), GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate)),
                 'claim', '--job', 'gated', '--holder', 'bob', 'gated.md')
    if not fifo:  # the marker-file gate gives up after 600 pauses and publishes without its release
        result = paused.finish()
        assert result.returncode == 0, result
        assert (base / 'pauses').read_text() == '600\n', (base / 'pauses').read_text()
        return
    assert paused.ready(base / 'gate.ready') == 'ready\n'
    assert paused.ready(base / 'spun') == 'spun\n', 'the FIFO gate gave up waiting for its release'
    assert run(env, 'check', 'gated.md').returncode == 0, 'the paused claim published before its gate opened'
    gate.touch()
    result = paused.finish()
    assert result.returncode == 0, result
    assert run(env, 'check', 'gated.md').returncode == 1


case('a FIFO gate waits for its release past any real-time cap', lambda base: gate_cap(base, True))
case('a marker-file gate still gives up after 600 pauses', lambda base: gate_cap(base, False))


def refused(base, env, *needles):
    result = run(env, 'list')
    assert result.returncode == 2 and not result.stdout, result
    rows = lines(result.stderr)
    assert len(rows) == 1 and rows[0]['event'] == 'error', rows
    for needle in needles:
        assert needle in rows[0]['detail'], rows
    assert not (base / 'store.git').exists(), 'a refused clock reached store discovery'


def without_opt_in(base):
    for selector in (None, '', '0'):
        env, _ = fixture(base / f'selector-{selector}')
        if selector is None:
            del env['GIT_LOCKS_TEST_HOOKS']
        else:
            env['GIT_LOCKS_TEST_HOOKS'] = selector
        refused(base / f'selector-{selector}', env, 'GIT_LOCKS_TEST_HOOKS=1')


case('GIT_LOCKS_CLOCK without GIT_LOCKS_TEST_HOOKS=1 exits 2', without_opt_in)


def unreadable(base):
    env, clock = fixture(base)
    clock.unlink()
    refused(base, env, 'GIT_LOCKS_CLOCK')
    clock.mkdir()
    refused(base, env, 'GIT_LOCKS_CLOCK')
    clock.rmdir()
    refused(base, dict(env, GIT_LOCKS_CLOCK=''), 'GIT_LOCKS_CLOCK')


case('an unreadable clock file exits 2 naming GIT_LOCKS_CLOCK', unreadable)


def non_decimal(base):
    env, clock = fixture(base)
    for text in ('', '\n', 'soon\n', '-1\n', '+5\n', '1.5\n', ' 5\n', '12\n13\n', '9223372036854775808\n',
                 '1234\x00garbage\n', '5\x00', '1000\n\n'):
        clock.write_text(text)
        refused(base, env, 'GIT_LOCKS_CLOCK')


case('a non-decimal clock file exits 2 naming GIT_LOCKS_CLOCK', non_decimal)


def exclusive(base):
    env, _ = fixture(base)
    refused(base, dict(env, GIT_LOCKS_NOW=str(T)), 'GIT_LOCKS_CLOCK', 'GIT_LOCKS_NOW')


case('GIT_LOCKS_CLOCK and GIT_LOCKS_NOW together exit 2', exclusive)

print(f'Test clock: {checks} passed; {len(failures)} failed', flush=True)
raise SystemExit(bool(failures))
