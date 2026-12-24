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
from contextlib import contextmanager

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))


def run(env, *args):
    result = subprocess.run([CLI, *args], env=env, text=True, capture_output=True, check=False)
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
            out, err = child.communicate()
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


@contextmanager
def weighted_wrapper(base, expected_status=0):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100')
    for name in ('cpu', 'cpu-b'):
        created = run(env, 'sem', 'create', name, '--capacity', '2')
        assert created.returncode == 0, created
    args = [CLI, 'with', '--job', 'j', '--holder', 'alice', '--ttl', '20', '--sem', 'cpu*2', '--sem', 'cpu-b', 'x.md',
            '--', 'sh', '-c', 'echo ready; cat >/dev/null']
    with subprocess.Popen(args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, text=True) as wrapper:
        try:
            assert wrapper.stdout.readline() == 'ready\n'
            yield env
        finally:
            _, diagnostics = wrapper.communicate()
    assert wrapper.returncode == expected_status, diagnostics


def reorder_slot_expiry(base, env):
    # Build a valid weighted record with expires last in a private fixture index.
    git = ['git', '--git-dir=' + env['GIT_LOCKS_STORE']]
    index_env = dict(env, GIT_INDEX_FILE=str(base / 'fixture-index'))
    root = state(env).strip()
    path = 'sem/cpu/slots/j'
    data = subprocess.check_output([*git, 'cat-file', 'blob', root + ':' + path])
    lines = data.splitlines(keepends=True)
    expiry, = [line for line in lines if line.startswith(b'expires: ')]
    lines.remove(expiry)
    expiry = expiry.replace(b'expires: ', b'expires: 000', 1)
    reordered = b'\n'.join(line.rstrip(b'\n') for line in [*lines, expiry]) + b'\n'
    oid = subprocess.check_output([*git, 'hash-object', '-w', '--stdin'], input=reordered).decode().strip()
    subprocess.run([*git, 'read-tree', root], env=index_env, check=True)
    subprocess.run([*git, 'update-index', '--cacheinfo', f'100644,{oid},{path}'], env=index_env, check=True)
    tree = subprocess.check_output([*git, 'write-tree'], env=index_env, text=True).strip()
    subprocess.run([*git, 'update-ref', 'refs/locks/state', tree, root], check=True)


def generation(env, name):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], 'rev-parse',
                                    f'refs/locks/state:sem/{name}/gen'])


def weighted_slots(base):
    with weighted_wrapper(base) as env:
        reorder_slot_expiry(base, env)
        generations = {name: generation(env, name) for name in ('cpu', 'cpu-b')}
        original = record(env)
        env['GIT_LOCKS_NOW'] = '105'
        result = run(env, 'extend', '--job', 'j', '--ttl', '30', '--acquisition', original['acquisition'])
        assert result.returncode == 0, result
        job = record(env)
        for name, count in (('cpu', 2), ('cpu-b', 1)):
            slot = json.loads(run(env, 'sem', 'show', name).stdout)['slots'][0]
            assert job['expires'] == slot['expires'] == 135, (job, slot)
            assert job['acquisition'] == slot['acquisition'] == original['acquisition']
            assert slot.get('count', 1) == count
            assert generation(env, name) != generations[name]
        assert json.loads(result.stdout)['semaphores'] == ['cpu', 'cpu-b']
    for name in ('cpu', 'cpu-b'):
        assert json.loads(run(env, 'sem', 'show', name).stdout)['slots'] == []
    assert run(env, 'show', '--job', 'j').returncode != 0


def refused_slots(base, mode):
    with weighted_wrapper(base, expected_status=125 if mode == 'superseded' else 0) as env:
        acquisition = record(env)['acquisition']
        env['GIT_LOCKS_NOW'] = '105'
        if mode == 'superseded':
            assert run(env, 'sem', 'release', 'cpu-b', '--job', 'j').returncode == 0
            replacement = run(env, 'sem', 'acquire', 'cpu-b', '--job', 'j', '--holder', 'alice')
            assert json.loads(replacement.stdout)['acquisition'] != acquisition
        elif mode == 'expired':
            refreshed = run(env, 'sem', 'acquire', 'cpu-b', '--job', 'j', '--holder', 'alice', '--ttl', '1')
            slot = json.loads(refreshed.stdout)
            assert slot['expires'] == 106 and slot['acquisition'] == acquisition
            env['GIT_LOCKS_NOW'] = '106'
        else:
            acquisition = 'wrong-acquisition'
        before = state(env)
        result = run(env, 'extend', '--job', 'j', '--ttl', '30', '--acquisition', acquisition)
        refusal(result, 'expired' if mode == 'expired' else 'superseded')
        assert state(env) == before, 'refused renewal modified the authoritative root'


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
case('guarded renewal of weighted slots', weighted_slots)
for slot_mode in ('superseded', 'expired', 'wrong-guard'):
    case(f'refuse weighted renewal: {slot_mode}', lambda base, mode=slot_mode: refused_slots(base, mode))
for value in ('', 'bad\nacquisition', 'bad\racquisition'):
    case(f'invalid guard {value!r}', lambda base, v=value: invalid_guard(base, v))
for mode in ('expired', 'superseded'):
    case(f'retry rechecks {mode}', lambda base, m=mode: race(base, m))
case('manual extend after expiry with no competing write', lambda base: race(base, 'no-competitor'))
case('late renewal after expiry leaves a competing acquisition', late_competitor)
print(f'renewal: {checks} cases passed; {len(failures)} failed')
assert not failures, failures
