#!/usr/bin/env python3
"""Renewal preserves live acquisition identity and rechecks after root contention."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import select
import signal
import tempfile
import threading

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))


def run(env, *args):
    result = subprocess.run([CLI, *args], env=env, text=True, capture_output=True, timeout=10, check=False)
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def setup(base):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100')
    result = run(env, 'claim', '--job', 'j', '--holder', 'alice', '--ttl', '5', 'x.md')
    assert result.returncode == 0, result
    return env, json.loads(result.stdout)['acquisition']


def state(env):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse', 'refs/locks/state'], text=True)


def record(env):
    result = run(env, 'show', '--job', 'j')
    assert result.returncode == 0, result
    return json.loads(result.stdout)


def refusal(result, reason):
    assert result.returncode == 1 and not result.stdout, result
    row = json.loads(result.stderr)
    assert row == {'event': 'refused', 'reason': reason, 'job': 'j'}, row


def expired(base, guarded):
    env, acquisition = setup(base)
    for clock in ('105', '106'):
        env['GIT_LOCKS_NOW'] = clock
        before = state(env)
        args = ['--acquisition', acquisition] if guarded else []
        refusal(run(env, 'extend', '--job', 'j', '--ttl', '20', *args), 'expired')
        assert state(env) == before
        checked = run(env, 'check', 'x.md')
        assert checked.returncode == 0 and json.loads(checked.stdout)['state'] == 'expired', checked


def guard(base):
    env, acquisition = setup(base)
    env['GIT_LOCKS_NOW'] = '104'
    before = state(env)
    refusal(run(env, 'extend', '--job', 'j', '--ttl', '20', '--acquisition', 'another-acquisition'), 'superseded')
    assert state(env) == before
    for ttl in ('20', '30'):
        old_record = record(env)['record']
        result = run(env, 'extend', '--job', 'j', '--ttl', ttl, '--acquisition', acquisition)
        assert result.returncode == 0 and not result.stderr, result
        current = record(env)
        assert current['acquisition'] == acquisition and current['record'] != old_record
        assert current['expires'] == 104 + int(ttl)


def invalid_guard(base, value):
    env, _ = setup(base)
    before = state(env)
    result = run(env, 'extend', '--job', 'j', '--ttl', '20', '--acquisition', value)
    assert result.returncode == 2 and not result.stdout, result
    assert state(env) == before


def race(base, mode):
    env, acquisition = setup(base)
    gate = base / 'gate'
    ready = base / 'gate.ready'
    os.mkfifo(ready)
    clock = base / 'clock'
    clock.write_text('100')
    env.pop('GIT_LOCKS_NOW')
    env['GIT_LOCKS_CLOCK'] = str(clock)
    paused = dict(env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate))
    # Keep the FIFO open for each publication pass, including any retry after release.
    with os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0) as events:
        child = subprocess.Popen([CLI, 'extend', '--job', 'j', '--ttl', '20', '--acquisition', acquisition],
                                 env=paused, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                 start_new_session=True)
        try:
            readable, _, _ = select.select([events, child.stdout, child.stderr], [], [])
            assert events in readable, 'renewal exited or wrote output before reaching publication'
            assert events.read(len(b'ready\n')) == b'ready\n', 'renewal did not announce publication'
            if mode != 'superseded':
                next_clock = base / 'clock.next'
                next_clock.write_text('106')
                next_clock.replace(clock)
            if mode == 'expired':
                winner = run(env, 'claim', '--job', 'other', '--holder', 'bob', 'other.md')
                assert winner.returncode == 0, winner
            if mode == 'superseded':
                winner = run(env, 'claim', '--job', 'j', '--holder', 'bob', 'x.md')
                assert winner.returncode == 0, winner
            before = state(env)
            gate.touch()
            out, err = child.communicate(timeout=10)
            result = subprocess.CompletedProcess([], child.returncode, out, err)
            if mode == 'no-competitor':
                # Manual extend checks liveness at its snapshot. With no
                # competing writer the old root still matches at publication.
                assert result.returncode == 0 and not err, result
                VALIDATOR.validate(json.loads(out))
                current = record(env)
                assert current['acquisition'] == acquisition and current['expires'] == 120, current
                assert state(env) != before, 'manual extend did not publish'
                return
            VALIDATOR.validate(json.loads(err))
            refusal(result, mode)
            assert state(env) == before, 'a stale renewal modified the winner'
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()


def late_competitor(base):
    """A renewal planned while the lease was live, held until a competitor acquired after expiry (git-stunts/locks#305).

    The claim (TTL 5, under the 11 seconds git-stunts/locks#294 names) expires at 105. The renewal reads the
    root and plans at 100, then waits at its publication gate while the test clock reaches 105, the expiry
    itself, and bob acquires x.md. The renewal must publish nothing over bob's acquisition. Every wait is an
    event: the gate announces itself on a FIFO, and a watcher writes `exited` there if the renewal ends first.
    """
    env, acquisition = setup(base)
    clock = base / 'clock'
    clock.write_text('100\n')
    env.pop('GIT_LOCKS_NOW')
    env['GIT_LOCKS_CLOCK'] = str(clock)
    gate = base / 'gate'
    announced = Path(str(gate) + '.ready')
    os.mkfifo(announced)
    held = os.fdopen(os.open(announced, os.O_RDWR), 'r')  # read and write ends held: no open ever blocks
    paused = dict(env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate))
    child = subprocess.Popen([CLI, 'extend', '--job', 'j', '--ttl', '20', '--acquisition', acquisition],
                             env=paused, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             start_new_session=True)
    outputs = []

    def watch():
        outputs.append(child.communicate())
        with open(announced, 'w') as writer:
            writer.write('exited\n')

    watcher = threading.Thread(target=watch)
    watcher.start()
    try:
        assert held.readline().strip() == 'ready', 'the renewal did not reach its publication'
        staged = base / 'clock.next'
        staged.write_text('105\n')
        staged.replace(clock)  # one rename: no reader sees a partial clock
        winner = run(env, 'claim', '--job', 'b', '--holder', 'bob', 'x.md')
        assert winner.returncode == 0, winner
        before = state(env)
        gate.touch()
        watcher.join()
        out, err = outputs[0]
        result = subprocess.CompletedProcess([], child.returncode, out, err)
        for line in err.splitlines():
            VALIDATOR.validate(json.loads(line))
        assert state(env) == before, f'the late renewal published over a competing acquisition: {result}'
        # bob's claim ended the expired job, so the replanned renewal finds it missing.
        assert result.returncode == 1 and not out, result
        assert json.loads(err) == {'event': 'missing', 'job': 'j'}, result
        checked = run(env, 'check', 'x.md')
        row = json.loads(checked.stdout)
        assert row['state'] == 'held' and row['holder'] == 'bob' and row['job'] == 'b', checked
    finally:
        if child.poll() is None:
            os.killpg(child.pid, signal.SIGKILL)
        watcher.join()
        held.close()


failures = []
checks = 0

def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-renew-') as tmp:
            body(Path(tmp))
        checks += 1
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        failures.append((label, str(error)))
        print(f'FAIL renewal ({label}): {error}', flush=True)


case('expired unguarded', lambda base: expired(base, False))
case('expired guarded', lambda base: expired(base, True))
case('live acquisition guard', guard)
for value in ('', 'bad\nacquisition', 'bad\racquisition'):
    case(f'invalid guard {value!r}', lambda base, v=value: invalid_guard(base, v))
for mode in ('expired', 'superseded'):
    case(f'retry rechecks {mode}', lambda base, m=mode: race(base, m))
case('manual extend after expiry with no competing write', lambda base: race(base, 'no-competitor'))
case('late renewal after expiry leaves a competing acquisition', late_competitor)
print(f'renewal: {checks} cases passed; {len(failures)} failed')
assert not failures, failures
