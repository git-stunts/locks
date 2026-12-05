#!/usr/bin/env python3
"""An explicit invalid release guard must never become an unguarded release."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import tempfile

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
# Every reservation here is live at one fixed instant; no case reads the wall clock.
FAKE_CLOCK = {'GIT_LOCKS_TEST_HOOKS': '1', 'GIT_LOCKS_NOW': '1000000'}


def run(env, *args):
    result = subprocess.run([CLI, *args], env=env, capture_output=True, text=True, timeout=10, check=False)
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def state(env):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'],
                                    'rev-parse', 'refs/locks/state'], timeout=10)


def exercise(base, kind, value):
    env = dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'), **FAKE_CLOCK)
    if kind == 'semaphore':
        assert run(env, 'sem', 'create', 'gpu', '--capacity', '1').returncode == 0
        claim = run(env, 'sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice', '--ttl', '300')
        args = ['sem', 'release', 'gpu', '--job', 'owner']
    else:
        claim = run(env, 'claim', '--job', 'owner', '--holder', 'alice', '--ttl', '300', 'held.md')
        args = ['release', '--job', 'owner']
        if kind == 'multi-job':
            assert run(env, 'claim', '--job', 'first', '--holder', 'alice', '--ttl', '300',
                       'first.md').returncode == 0
            args = ['release', '--job', 'first', '--job', 'owner']
    assert claim.returncode == 0, claim
    before = state(env)
    if value == 'matching':
        guard = ['--acquisition', json.loads(claim.stdout)['acquisition']]
    elif value == 'omitted':
        guard = []
    else:
        guard = ['--acquisition', value]
    result = run(env, *args, *guard)
    if value in ('matching', 'omitted'):
        assert result.returncode == 0 and not result.stderr, result
        assert all(json.loads(line)['event'] == 'released' for line in result.stdout.splitlines()), result
        assert state(env) != before
    elif value in STALE:
        assert result.returncode == 0 and not result.stderr, result
        row = json.loads(result.stdout)
        assert row['event'] == 'nothing' and row['reason'] == 'superseded', result
        assert state(env) == before
    else:
        assert result.returncode == 2 and not result.stdout, (kind, repr(value), result)
        error = json.loads(result.stderr)
        assert error['event'] == 'error' and error['reason'] == 'usage', result
        assert state(env) == before, 'invalid guard changed authority'


# Well-formed guards that match nothing. Glob characters are literal bytes: as shell
# patterns, '*' and '[0-9]*' would match the generated acquisition.
STALE = ('stale-acquisition', '*', '[0-9]*', '?*')

failures = []
checks = 0
for kind in ('path', 'semaphore', 'multi-job'):
    values = ('', '\n', '\r', 'two\nlines', 'two\rlines', os.fsdecode(b'bad-\x80'), 'matching', 'omitted')
    if kind != 'multi-job':
        values += STALE
    for value in values:
        with tempfile.TemporaryDirectory(prefix='locks-release-guard-') as tmp:
            try:
                exercise(Path(tmp), kind, value)
                checks += 1
                print('PASS', kind, repr(value), flush=True)
            except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
                failures.append((kind, repr(value), repr(error)))
                print('FAIL', *failures[-1], flush=True)
def guard_pair(base, kind, mode, reverse):
    env = dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'), **FAKE_CLOCK)
    if kind == 'semaphore':
        assert run(env, 'sem', 'create', 'gpu', '--capacity', '1').returncode == 0
        claim = run(env, 'sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice', '--ttl', '300')
        release = ['sem', 'release', 'gpu', '--job', 'owner']
        contender = ['sem', 'acquire', 'gpu', '--job', 'other', '--holder', 'bob']
        refusal = {'event': 'refused', 'reason': 'capacity'}
    else:
        claim = run(env, 'claim', '--job', 'owner', '--holder', 'alice', '--ttl', '300', 'held.md')
        release = ['release', '--job', 'owner']
        contender = ['claim', '--job', 'other', '--holder', 'bob', 'held.md']
        refusal = {'event': 'refused', 'path': 'held.md', 'job': 'owner'}
    assert claim.returncode == 0, claim
    receipt = json.loads(claim.stdout)
    before = state(env)
    record = receipt['record'] if mode != 'stale-record' else '0' * len(receipt['record'])
    acquisition = receipt['acquisition'] if mode != 'stale-acquisition' else 'stale-owner'
    options = [('--record', record), ('--acquisition', acquisition)]
    if mode == 'record-as-acquisition':
        options = [('--acquisition', receipt['record'])]
    if reverse:
        options.reverse()
    result = run(env, *release, *(value for pair in options for value in pair))
    assert result.returncode == 0 and not result.stderr, result
    row = json.loads(result.stdout)
    if mode == 'matching':
        assert row['event'] == 'released' and state(env) != before, result
    else:
        assert row['event'] == 'nothing' and row['reason'] == 'superseded', result
        assert state(env) == before, 'mismatched guard changed authority'
        denied = run(env, *contender)
        row = json.loads(denied.stderr)
        assert denied.returncode == 1 and refusal.items() <= row.items(), denied


for kind in ('semaphore', 'path'):
    for mode in ('matching', 'stale-record', 'stale-acquisition', 'record-as-acquisition'):
        # record-as-acquisition supplies one option, so reversing its order repeats the case.
        for reverse in ((False,) if mode == 'record-as-acquisition' else (False, True)):
            with tempfile.TemporaryDirectory(prefix='locks-guard-pair-') as tmp:
                try:
                    guard_pair(Path(tmp), kind, mode, reverse)
                    checks += 1
                    print('PASS', kind, 'guards', mode, reverse, flush=True)
                except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
                    failures.append((kind + ' guards', mode, reverse, repr(error)))
                    print('FAIL', *failures[-1], flush=True)


def absent_guard(base, kind):
    """A well-formed guard on an absent job or slot keeps the unguarded absence result."""
    env = dict(BASE, GIT_LOCKS_STORE=str(base / 'store.git'), **FAKE_CLOCK)
    if kind == 'semaphore':
        assert run(env, 'sem', 'create', 'gpu', '--capacity', '1').returncode == 0
        assert run(env, 'sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice').returncode == 0
        release = ['sem', 'release', 'gpu', '--job', 'missing']
    else:
        assert run(env, 'claim', '--job', 'owner', '--holder', 'alice', 'held.md').returncode == 0
        release = ['release', '--job', 'missing']
    before = state(env)
    unguarded = run(env, *release)
    guarded = run(env, *release, '--acquisition', 'stale-owner')
    assert unguarded.returncode == 0 and not unguarded.stderr, unguarded
    assert json.loads(unguarded.stdout)['event'] == 'nothing', unguarded
    assert 'reason' not in json.loads(unguarded.stdout), 'absence must not claim the guard was stale'
    assert (guarded.returncode, guarded.stdout, guarded.stderr) == \
        (unguarded.returncode, unguarded.stdout, unguarded.stderr), (guarded, unguarded)
    assert state(env) == before, 'an absent guard changed authority'


for kind in ('path', 'semaphore'):
    with tempfile.TemporaryDirectory(prefix='locks-absent-guard-') as tmp:
        try:
            absent_guard(Path(tmp), kind)
            checks += 1
            print('PASS absent guard', kind, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append(('absent guard', kind, repr(error)))
            print('FAIL', *failures[-1], flush=True)

print(f'{checks} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
