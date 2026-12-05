#!/usr/bin/env python3
"""CLI time boundaries, checked against Python integers and controlled clocks.

No case reads the wall clock, sleeps, or bounds anything by elapsed real time: the CLI's
clock is GIT_LOCKS_NOW or GIT_LOCKS_CLOCK. The latter announces each wait through
a FIFO. Publication races are forced at a separate FIFO gate.
"""
import subprocess
from pathlib import Path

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

LIMIT = 2**63 - 1
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
checks = 0
failures = []
started = []  # every CLI process of the current case, so a failed case cannot leave one paused


class Run:
    """A CLI process whose exit is an event, so a readiness read cannot outlive it."""

    def __init__(self, env, *args, data=None):
        self.process = subprocess.Popen([CLI, *args], env=env, text=True, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        started.append(self.process)
        self.events = queue.Queue()
        self.result = None
        threading.Thread(target=self._drain, args=(data,), daemon=True).start()

    def _drain(self, data):
        stdout, stderr = self.process.communicate(data)
        self.result = subprocess.CompletedProcess(self.process.args[1:], self.process.returncode, stdout, stderr)
        self.events.put(('exit', None))

    def next(self, fifo):
        # Return the readiness line or process exit, whichever comes first.
        def read():
            with open(fifo, encoding='utf-8') as stream:
                line = stream.readline()
            self.events.put(('ready', line))
        threading.Thread(target=read, daemon=True).start()
        kind, line = self.events.get()
        return (kind, line) if kind == 'ready' else (kind, self.result)

    def ready(self, fifo):
        kind, result = self.next(fifo)
        assert kind == 'ready', f'exited {result.returncode} before writing {fifo.name}: {result.stderr!r}'
        return result

    def exit_without_wait(self, fifo):
        kind, result = self.next(fifo)
        assert kind == 'exit', f'expected exit, but the clock announced another wait at {result!r}'
        return result

    def finish(self):
        while self.events.get()[0] != 'exit':
            pass
        return self.result


def invoke(env, *args, data=None):
    return checked(Run(env, *args, data=data).finish())


def checked(result):
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def refs(env):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'for-each-ref',
                                    '--format=%(refname) %(objectname)'], text=True)


def environment(base, clock='1000000'):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW=clock)
    assert invoke(env, 'sem', 'create', 'gpu', '--capacity', '2').returncode == 0
    assert invoke(env, 'claim', '--job', 'held', '--holder', 'alice', '--ttl', '1', 'held.md').returncode == 0
    return env


def action(kind, value, marker):
    if kind == 'claim':
        return ['claim', '--job', 'new', '--holder', 'bob', '--ttl', value, 'new.md'], None
    if kind == 'extend':
        return ['extend', '--job', 'held', '--ttl', value], None
    if kind == 'batch':
        return ['batch'], f'job: first\nholder: bob\nttl: 1\npaths:\nfirst.md\n\njob: new\nholder: bob\nttl: {value}\npaths:\nnew.md\n'
    if kind == 'sem':
        return ['sem', 'acquire', 'gpu', '--job', 'new', '--holder', 'bob', '--ttl', value], None
    args = ['with', '--job', 'new', '--holder', 'bob', '--ttl', value]
    if kind == 'with-sem':
        args += ['--sem', 'gpu']
    return [*args, 'new.md', '--', 'touch', str(marker)], None


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-time-') as tmp:
            body(Path(tmp))
        checks += 1
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        detail = error.message if isinstance(error, jsonschema.ValidationError) else str(error)
        failures.append((label, detail))
        print(f'FAIL {label}: {detail}', flush=True)
    finally:
        for process in started:  # a failed case may leave a CLI paused at a gate
            if process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
        started.clear()


def invalid_ttl(base, kind, value):
    env = environment(base)
    before = refs(env)
    marker = base / 'ran'
    args, data = action(kind, value, marker)
    result = invoke(env, *args, data=data)
    assert result.returncode == 2 and not result.stdout, (result.returncode, result.stdout, result.stderr)
    assert json.loads(result.stderr)['reason'] == 'usage', result.stderr
    assert refs(env) == before and not marker.exists(), 'rejected time changed authority or ran command'


bad_ttls = ['0', '-1', '+1', '1+1', str(LIMIT), str(LIMIT - 1000000 + 1),
            str(LIMIT + 1), str(2**64 + 1), '9' * 128]
for kind in ('claim', 'extend', 'batch', 'sem', 'with', 'with-sem'):
    for value in bad_ttls:
        case(f'{kind} rejects ttl {value}', lambda base, k=kind, v=value: invalid_ttl(base, k, v))


def valid_time(base, kind, clock, ttl):
    env = environment(base, clock)
    args, data = action(kind, ttl, base / 'ran')
    result = invoke(env, *args, data=data)
    assert result.returncode == 0, (result.returncode, result.stdout, result.stderr)
    lines = [json.loads(line) for line in (result.stdout + result.stderr).splitlines()]
    timed = [row for row in lines if row.get('job') in ('new', 'held') and 'expires' in row]
    assert timed and all(row['expires'] == int(clock) + int(ttl) for row in timed), lines
    assert invoke(env, 'doctor').returncode == 0


for kind in ('claim', 'extend', 'batch', 'sem', 'with', 'with-sem'):
    for clock, ttl in [('0008', '010'), ('0', str(LIMIT)), (str(LIMIT - 1), '1'),
                       ('000000', '0' * 256 + '10')]:
        case(f'{kind} decimal clock={clock} ttl={ttl}', lambda base, k=kind, c=clock, t=ttl: valid_time(base, k, c, t))


def bad_clock(base, value):
    env = environment(base)
    before = refs(env)
    marker = base / 'ran'
    value = value.replace('MARKER', str(marker))
    env['GIT_LOCKS_NOW'] = value
    for args in [('check', 'free.md'), ('claim', '--job', 'new', '--holder', 'bob', 'new.md'),
                 ('sem', 'create', 'bad', '--capacity', '1'), ('extend', '--job', 'held', '--ttl', '1'),
                 ('with', '--job', 'new', '--holder', 'bob', 'new.md', '--', 'touch', str(marker))]:
        result = invoke(env, *args)
        assert result.returncode == 2 and not result.stdout, (args, result.returncode, result.stdout, result.stderr)
        assert json.loads(result.stderr)['reason'] == 'usage'
        assert refs(env) == before and not marker.exists()


for value in ('', '+5', '-1', 'abc', '08x', '1+1', str(LIMIT + 1), '9' * 128, 'arr[$(touch MARKER)]'):
    case(f'invalid clock {value}', lambda base, v=value: bad_clock(base, v))


def set_clock(clock, value):
    # Publish a complete sample in one rename, as the clock fixture does.
    staged = clock.with_name(clock.name + '.next')
    staged.write_text(f'{value}\n')
    os.replace(staged, clock)


def use_clock_file(base, env, value):
    clock = base / 'clock'
    set_clock(clock, value)
    del env['GIT_LOCKS_NOW']
    env['GIT_LOCKS_CLOCK'] = str(clock)
    return clock


def invalid_wait(base, value):
    env = environment(base)
    use_clock_file(base, env, 100)
    before = refs(env)
    marker = base / 'ran'
    result = invoke(env, 'with', '--job', 'new', '--holder', 'bob', '--wait', value,
                    '--sem', 'gpu', 'free.md', '--', 'touch', str(marker))
    assert result.returncode == 2 and not result.stdout, (result.returncode, result.stdout, result.stderr)
    assert json.loads(result.stderr)['reason'] == 'usage'
    assert refs(env) == before and not marker.exists()
    result = invoke(env, 'sem', 'acquire', 'gpu', '--job', 'new', '--holder', 'bob', '--wait', value)
    assert result.returncode == 2 and not result.stdout
    assert refs(env) == before


for value in ('-1', '+1', '1+1', str(LIMIT), str(LIMIT + 1), str(2**64 + 1), '9' * 128):
    case(f'invalid wait {value}', lambda base, v=value: invalid_wait(base, v))


def decimal_wait(base, value, seconds, code=1):
    env = environment(base)
    clock = use_clock_file(base, env, 100)
    ready = base / 'clock.ready'
    os.mkfifo(ready)
    before = refs(env)
    waiter = Run(env, 'with', '--job', 'new', '--holder', 'bob', '--wait', value,
                 'held.md', '--', 'touch', str(base / 'ran'))
    if seconds != 0:
        assert waiter.ready(ready) == '101\n'
        if code == 2:
            set_clock(clock, 99)
        else:
            deadline = 100 + seconds
            set_clock(clock, deadline - 1)
            assert waiter.ready(ready) == f'{deadline}\n', 'the penultimate second must still allow another attempt'
            set_clock(clock, deadline)
    result = checked(waiter.exit_without_wait(ready))
    assert result.returncode == code and not result.stdout, result
    assert refs(env) == before and not (base / 'ran').exists()
    row = json.loads(result.stderr)
    if code == 2:
        assert row['reason'] == 'clock', row
    else:
        assert row['event'] == 'refused', row


case('08 waits eight decimal seconds', lambda base: decimal_wait(base, '08', 8))
case('010 waits ten decimal seconds', lambda base: decimal_wait(base, '010', 10))
case('long leading-zero wait', lambda base: decimal_wait(base, '0' * 256 + '10', 10))
case('zero wait', lambda base: decimal_wait(base, '0000', 0))
case('a test clock reversal fails explicitly', lambda base: decimal_wait(base, '10', 10, code=2))


def invalid_clock_file(base, value):
    env = environment(base)
    clock = use_clock_file(base, env, 100 if value is None else value)
    if value is None:
        clock.unlink()
    before = refs(env)
    result = invoke(env, 'claim', '--job', 'new', '--holder', 'bob', 'new.md')
    assert result.returncode == 2 and not result.stdout, result
    row = json.loads(result.stderr)
    assert row['reason'] == 'usage' and 'GIT_LOCKS_CLOCK' in row['detail'], row
    assert refs(env) == before


for value in ('-1', '+5', 'abc', str(LIMIT + 1), None):
    case(f'invalid test clock file {value!r}', lambda base, v=value: invalid_clock_file(base, v))


def fresh_retry(base, kind, overflow=False):
    env = environment(base, '100')
    clock = use_clock_file(base, env, 100)
    gate = base / 'gate'
    os.mkfifo(base / 'gate.ready')
    env['GIT_LOCKS_PAUSE_BEFORE_COMMIT'] = str(gate)
    args, data = action(kind, str(LIMIT - 100) if overflow else '10', base / 'ran')
    racer = Run(env, *args, data=data)
    assert racer.ready(base / 'gate.ready') == 'ready\n', 'racer did not reach commit gate'
    other = dict(env, GIT_LOCKS_NOW='100')
    other.pop('GIT_LOCKS_PAUSE_BEFORE_COMMIT')
    other.pop('GIT_LOCKS_CLOCK')
    assert invoke(other, 'claim', '--job', 'other', '--holder', 'other', 'other.md').returncode == 0
    set_clock(clock, 200)
    # A retry passes the gate again: without the FIFO it leaves a marker file and finds the gate open.
    (base / 'gate.ready').unlink()
    gate.touch()
    result = racer.finish()
    stdout, stderr = result.stdout, result.stderr
    if overflow:
        assert result.returncode == 2 and not stdout, (stdout, stderr)
        assert json.loads(stderr)['reason'] == 'usage'
        if kind == 'claim':
            assert invoke(other, 'show', '--job', 'new').returncode == 1
        else:
            assert json.loads(invoke(other, 'sem', 'show', 'gpu').stdout)['live'] == 0
    else:
        assert result.returncode == 0 and not stderr, (stdout, stderr)
        row = json.loads(stdout)
        assert row['claimed'] == 200 and row['expires'] == 210, row


for kind in ('claim', 'sem'):
    case(f'{kind} refreshes time after a lost publication', lambda base, k=kind: fresh_retry(base, k))
    case(f'{kind} rechecks expiry overflow after a lost publication', lambda base, k=kind: fresh_retry(base, k, True))

def clock_failure_cleanup(base):
    env = environment(base)
    clock = use_clock_file(base, env, 100)
    ready = base / 'clock.ready'
    os.mkfifo(ready)
    before = refs(env)
    waiter = Run(env, 'with', '--job', 'new', '--holder', 'bob', '--wait', '10',
                 '--sem', 'gpu', 'held.md', '--', 'touch', str(base / 'ran'))
    assert waiter.ready(ready) == '101\n'
    clock.unlink()
    result = checked(waiter.exit_without_wait(ready))
    assert result.returncode == 2 and not result.stdout, result
    events = [json.loads(line) for line in result.stderr.splitlines()]
    assert [row.get('event') for row in events] == ['error'], events
    assert events[0]['reason'] == 'clock', events
    assert refs(env) == before and not (base / 'ran').exists()
    set_clock(clock, 100)
    assert json.loads(invoke(env, 'sem', 'show', 'gpu').stdout)['live'] == 0


case('clock failure in an atomic path/slot wait publishes neither resource', clock_failure_cleanup)

print(f'time arithmetic: {checks} cases passed; {len(failures)} failed')
assert not failures, failures
