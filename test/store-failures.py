#!/usr/bin/env python3
"""Real Git permission/lock faults and publication retry classification.

No case reads the wall clock, sleeps, or bounds anything by elapsed real time: the Git shim
announces a publication attempt on a FIFO and holds it until the test releases it, retries
are counted, and every other wait is for process exit.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import json
import os
import queue
import shutil
import signal
import tempfile
import threading
from collections import Counter

import jsonschema
from candidate import CANDIDATE, CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

GIT = shutil.which('git')
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
failures = []
checks = 0


def run(env, *args, data=None):
    process = subprocess.Popen([CLI, *args], env=env, text=True, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        out, err = process.communicate(data)
    except BaseException:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        raise
    return subprocess.CompletedProcess(args, process.returncode, out, err)


def git(env, *args):
    return subprocess.check_output([GIT, '--git-dir=' + env['GIT_LOCKS_STORE'], *args], text=True)


def roots(env):
    return git(env, 'for-each-ref', '--format=%(refname) %(objectname)')


def blobs(env):
    return Counter(git(env, 'cat-file', '--batch-all-objects', '--batch-check=%(objecttype)').splitlines())['blob']


def setup(base):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000')
    for args in [('claim', '--job', 'held', '--holder', 'alice', '--ttl', '1', 'held.md'),
                 ('sem', 'create', 'gpu', '--capacity', '2'),
                 ('sem', 'acquire', 'gpu', '--job', 'held', '--holder', 'alice', '--ttl', '1')]:
        result = run(env, *args)
        assert result.returncode == 0, result.stderr
    shim = base / 'shim'
    shim.mkdir()
    script = '''#!/usr/bin/python3
import json, os, subprocess, sys
from pathlib import Path
args = sys.argv[1:]
if 'hash-object' in args and '-w' not in args and os.environ.get('INJECT_HASH_FAILURE'):
    print('fatal: injected hash failure', file=sys.stderr)
    sys.exit(128)
if 'update-ref' not in args:
    os.execv(os.environ['REAL_GIT'], [os.environ['REAL_GIT'], *args])
data = sys.stdin.read()
if os.environ.get('INJECT_WRITE_FAILURE'):
    result = subprocess.CompletedProcess(args, 128, '', 'fatal: injected permission failure\\nwith "quotes"\\n')
else:
    result = subprocess.run([os.environ['REAL_GIT'], *args], input=data, text=True, capture_output=True)
with open(os.environ['WRITES_LOG'], 'a') as log:
    log.write(json.dumps({'input': data, 'exit': result.returncode, 'stderr': result.stderr}) + '\\n')
gate = os.environ.get('WRITE_GATE')
if gate and len(Path(os.environ['WRITES_LOG']).read_text().splitlines()) == 1:
    # The first publication attempt has finished: announce its status, then hold until the test opens the gate.
    with open(gate + '.ready', 'w') as ready:
        ready.write(f'{result.returncode}\\n')
    with open(gate) as release:
        release.read()
print(result.stdout, end='')
print(result.stderr, end='', file=sys.stderr)
sys.exit(result.returncode)
'''
    (shim / 'git').write_text(script)
    (shim / 'git').chmod(0o755)
    env.update(PATH=str(shim) + os.pathsep + env['PATH'], REAL_GIT=GIT, WRITES_LOG=str(base / 'writes.jsonl'))
    return env


def writes(env):
    path = Path(env['WRITES_LOG'])
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def command(kind):
    if kind == 'claim':
        return ['claim', '--job', 'new', '--holder', 'bob', 'new.md'], None
    if kind == 'batch':
        return ['batch'], 'job: new\nholder: bob\npaths:\nnew.md\n'
    if kind == 'extend':
        return ['extend', '--job', 'held', '--ttl', '10'], None
    if kind == 'release':
        return ['release', '--job', 'held'], None
    if kind == 'sweep':
        return ['sweep'], None
    if kind == 'with':
        return ['with', '--job', 'new', '--holder', 'bob', '--wait', '10', 'new.md', '--', 'echo', 'MUST-NOT-RUN'], None
    return {'sem-create': ['sem', 'create', 'new', '--capacity', '1'],
            'sem-acquire': ['sem', 'acquire', 'gpu', '--job', 'new', '--holder', 'bob'],
            'sem-release': ['sem', 'release', 'gpu', '--job', 'held'],
            'sem-delete': ['sem', 'delete', 'gpu']}[kind], None


def assert_error(result):
    assert result.returncode == 2 and not result.stdout, (result.returncode, result.stdout, result.stderr)
    row = json.loads(result.stderr)
    VALIDATOR.validate(row)
    assert row['reason'] == 'store-write', row


def permanent(base, kind):
    env = setup(base)
    if kind in ('sweep', 'sem-delete'):
        env['GIT_LOCKS_NOW'] = '1000002'
    env['INJECT_WRITE_FAILURE'] = '1'
    before = roots(env)
    count = blobs(env)
    args, data = command(kind)
    result = run(env, *args, data=data)
    assert_error(result)
    assert roots(env) == before
    assert len(writes(env)) == 1, writes(env)
    assert blobs(env) - count <= (2 if kind.startswith('sem-') else 1), 'failure replanned and rewrote records'


# Stands in for sleep on the CLI's PATH: each pause passes at once and its argument is logged, so the
# test checks the retry pacing by what the CLI asked for, not by how long the run took.
FAKE_SLEEP = '''#!/bin/sh
printf '%s\\n' "$*" >>"$SLEEP_LOG"
'''


def lockfile(base, *, transient, retry_clock):
    env = setup(base)
    (base / 'shim' / 'sleep').write_text(FAKE_SLEEP)
    (base / 'shim' / 'sleep').chmod(0o755)
    env['SLEEP_LOG'] = str(base / 'pauses')
    git(env, 'config', 'core.filesRefLockTimeout', '-1') # repository config must not turn bounded retries into an infinite wait
    lock = Path(env['GIT_LOCKS_STORE']) / 'refs/locks/state.lock'
    lock.write_text('owned by another writer\n')
    count = blobs(env)
    before = roots(env)
    if transient:
        gate = base / 'write-gate'
        os.mkfifo(gate)
        os.mkfifo(base / 'write-gate.ready')
        env['WRITE_GATE'] = str(gate)
    process = subprocess.Popen([CLI, 'claim', '--job', 'new', '--holder', 'bob', 'new.md'],
                               env=env, text=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, start_new_session=True)
    events = queue.Queue()
    outcome = {}

    def drain():
        outcome['out'], outcome['err'] = process.communicate()
        events.put(('exit', None))

    threading.Thread(target=drain, daemon=True).start()
    try:
        if transient:
            def announcement():
                with open(base / 'write-gate.ready', encoding='utf-8') as ready:
                    events.put(('ready', ready.read()))
            # Whichever comes first: the shim's report that the first attempt ended, or the CLI's exit.
            threading.Thread(target=announcement, daemon=True).start()
            kind, status = events.get()
            assert kind == 'ready', f'exited {process.returncode} before its first publication attempt: {outcome}'
            assert status != '0\n', f'the first attempt did not fail on the lock: {status!r}'
            # Only the test, acting as the other writer, removes its lock file, then lets the attempt return.
            lock.unlink()
            with open(gate, 'w'):
                pass
        while events.get()[0] != 'exit':
            pass
        result = subprocess.CompletedProcess([], process.returncode, outcome['out'], outcome['err'])
        assert blobs(env) - count == 1, 'lock contention rebuilt the candidate record'
        assert len({row['input'] for row in writes(env)}) == 1, 'lock retry changed the publication candidate'
        pauses = (base / 'pauses').read_text().splitlines() if (base / 'pauses').exists() else []
        if transient:
            assert result.returncode == 0 and not result.stderr, result
            assert len(writes(env)) == 2, f'expected one failed attempt and one retry, got {writes(env)}'
            retry_count = 1
        else:
            assert_error(result)
            assert roots(env) == before
            assert lock.read_text() == 'owned by another writer\n'
            # Six attempts on the same candidate, then a store error: never replanned as stale state.
            assert len(writes(env)) == 6, f'abandoned lock: expected 6 bounded attempts, got {len(writes(env))}'
            retry_count = 5
        # Rust's in-process pauses are measured at the backend's injected clock in tests/publish.rs.
        expected_pauses = ['0.02'] * retry_count if retry_clock == 'subprocess' else []
        assert pauses == expected_pauses, f'expected subprocess pauses {expected_pauses}, got {pauses}'
        print(f'root lock: transient={transient}, attempts={len(writes(env))}, new_blobs=1')
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def readonly(base, target):
    env = setup(base)
    store = Path(env['GIT_LOCKS_STORE'])
    before = roots(env)
    if target == 'objects':
        directories = [path for path in (store / 'objects').rglob('*') if path.is_dir()]
        directories.append(store / 'objects')
    else:
        directories = [store / 'refs/locks']
    try:
        for path in directories:
            path.chmod(0o555)
        result = run(env, 'claim', '--job', 'new', '--holder', 'bob', 'new.md')
        assert_error(result)
        assert roots(env) == before
        assert len(writes(env)) == (0 if target == 'objects' else 1)
    finally:
        for path in directories:
            path.chmod(0o755)


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-write-') as tmp:
            body(Path(tmp))
        checks += 1
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        detail = error.message if isinstance(error, jsonschema.ValidationError) else str(error)
        failures.append((label, detail))
        print(f'FAIL {label}: {detail}', flush=True)


def migration_failure(base):
    env = setup(base)
    entries = git(env, 'ls-tree', '-r', 'refs/locks/state').splitlines()
    for row in entries:
        metadata, name = row.split('\t')
        git(env, 'update-ref', 'refs/locks/' + name, metadata.split()[2])
    git(env, 'update-ref', '-d', 'refs/locks/state')
    env['INJECT_WRITE_FAILURE'] = '1'
    before = roots(env)
    result = run(env, 'migrate', '--offline')
    assert_error(result)
    assert roots(env) == before and len(writes(env)) == 1


def read_hash_failure(base):
    env = setup(base)
    env['INJECT_HASH_FAILURE'] = '1'
    before = roots(env)
    result = run(env, 'check', 'free.md')
    assert result.returncode == 2 and not result.stdout
    row = json.loads(result.stderr)
    VALIDATOR.validate(row)
    assert row['reason'] == 'store-read'
    assert roots(env) == before and not writes(env)


def packed_lock(base):
    env = setup(base)
    entries = git(env, 'ls-tree', '-r', 'refs/locks/state').splitlines()
    for row in entries:
        metadata, name = row.split('\t')
        git(env, 'update-ref', 'refs/locks/' + name, metadata.split()[2])
    git(env, 'update-ref', '-d', 'refs/locks/state')
    git(env, 'pack-refs', '--all', '--prune')
    git(env, 'config', 'core.packedRefsTimeout', '-1')
    lock = Path(env['GIT_LOCKS_STORE']) / 'packed-refs.lock'
    lock.write_text('owned packed refs lock\n')
    before = roots(env)
    result = run(env, 'migrate', '--offline')
    assert_error(result)
    assert roots(env) == before and len(writes(env)) == 1
    assert lock.read_text() == 'owned packed refs lock\n'


parser = argparse.ArgumentParser()
parser.add_argument('--red', action='store_true', help='only the initial permanent-error and abandoned-lock reproductions')
parser.add_argument('--retry-clock', choices=('subprocess', 'in-process'), default='subprocess',
                    help='where the candidate schedules publication pauses')
args = parser.parse_args()
if args.retry_clock == 'in-process' and not CANDIDATE:
    parser.error('--retry-clock in-process requires LOCKS_TEST_CANDIDATE')
kinds = ('claim',) if args.red else ('claim', 'batch', 'extend', 'release', 'sweep', 'with', 'sem-create', 'sem-acquire', 'sem-release', 'sem-delete')
for kind in kinds:
    case(f'{kind}: permanent publication failure', lambda base, k=kind: permanent(base, k))
case('abandoned root lock', lambda base: lockfile(base, transient=False, retry_clock=args.retry_clock))
if not args.red:
    case('transient root lock', lambda base: lockfile(base, transient=True, retry_clock=args.retry_clock))
    case('read-only refs', lambda base: readonly(base, 'refs'))
    case('read-only objects', lambda base: readonly(base, 'objects'))
    case('failed offline migration', migration_failure)
    case('path hash read failure', read_hash_failure)
    case('packed-refs lock during migration', packed_lock)
print(f'store write failures: {checks} cases passed; {len(failures)} failed')
assert not failures, failures
