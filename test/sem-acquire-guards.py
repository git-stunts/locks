#!/usr/bin/env python3
"""sem acquire refuses the release-only guards; sem release still honors them (#130)."""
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
SLOT = 'refs/locks/state:sem/gpu/slots/j'


def run(env, *args):
    result = subprocess.run([CLI, *args], env=env, cwd=env['HOME'], capture_output=True, text=True, check=False)
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def git(env, *args):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], *args], text=True).strip()


def fields(text):
    return dict(line.split(': ', 1) for line in text.splitlines() if ': ' in line)


def snapshot(env):
    """Root OID plus the slot's record OID, expiry and acquisition, read from the store itself."""
    record = git(env, 'rev-parse', SLOT)
    body = fields(git(env, 'cat-file', 'blob', record))
    return {'root': git(env, 'rev-parse', 'refs/locks/state'), 'record': record,
            'expires': body['expires'], 'acquisition': body['acquisition']}


def held(base):
    """A store with semaphore gpu and one live slot for job j acquired at t=1000000 with ttl 300."""
    env = dict(BASE, HOME=str(base), GIT_LOCKS_STORE=str(base / 'store.git'),
               GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000', LC_ALL='C')
    assert run(env, 'sem', 'create', 'gpu', '--capacity', '1').returncode == 0
    claim = run(env, 'sem', 'acquire', 'gpu', '--job', 'j', '--holder', 'alice', '--ttl', '300')
    assert claim.returncode == 0, claim
    receipt = json.loads(claim.stdout)
    # Advance the fake clock so an unguarded refresh would visibly move the expiry.
    env['GIT_LOCKS_NOW'] = '1000100'
    return env, receipt


def refused(result, flag):
    assert result.returncode == 2 and not result.stdout, result
    lines = result.stderr.splitlines()
    assert len(lines) == 1, result
    error = json.loads(lines[0])
    assert error['event'] == 'error' and error['reason'] == 'usage', result
    assert flag in error['detail'], result


def acquire_with_guard(base, flag, which):
    env, receipt = held(base)
    other_oid = git(env, 'rev-parse', 'refs/locks/state')  # a valid object ID that is not the slot record
    value = {('--acquisition', 'different'): 'a-different-acquisition',
             ('--acquisition', 'matching'): receipt['acquisition'],
             ('--record', 'different'): other_oid,
             ('--record', 'matching'): receipt['record']}[(flag, which)]
    if which == 'different':
        assert value not in (receipt['acquisition'], receipt['record']), 'the different guard must not match'
    before = snapshot(env)
    refused(run(env, 'sem', 'acquire', 'gpu', '--job', 'j', '--holder', 'alice', flag, value, '--ttl', '60'), flag)
    assert snapshot(env) == before, 'a refused acquire changed the slot'
    # The guard is refused even when it follows every other option, or precedes them.
    refused(run(env, 'sem', 'acquire', 'gpu', flag, value, '--job', 'j', '--holder', 'alice', '--ttl', '60'), flag)
    assert snapshot(env) == before, 'a refused acquire changed the slot'
    # Control: the same acquire without the guard refreshes the slot.
    refresh = run(env, 'sem', 'acquire', 'gpu', '--job', 'j', '--holder', 'alice', '--ttl', '60')
    assert refresh.returncode == 0, refresh
    assert snapshot(env)['expires'] != before['expires'], 'control refresh did not move the expiry'


def acquire_refused_before_reading(base, flag):
    """The refusal happens during option parsing, before the semaphore is read or any reservation is written."""
    env, receipt = held(base)
    value = 'some-acquisition' if flag == '--acquisition' else receipt['record']
    before = git(env, 'for-each-ref', '--format=%(refname) %(objectname)')
    # A missing semaphore would be exit 1 "missing" if the store were read first.
    refused(run(env, 'sem', 'acquire', 'absent', '--job', 'j', '--holder', 'alice', flag, value), flag)
    assert git(env, 'for-each-ref', '--format=%(refname) %(objectname)') == before, 'a refused acquire wrote a ref'


def release_with_guards(base, guards):
    env, receipt = held(base)
    values = {'--acquisition': receipt['acquisition'], '--record': receipt['record']}
    before = git(env, 'rev-parse', 'refs/locks/state')
    result = run(env, 'sem', 'release', 'gpu', '--job', 'j', *(part for flag in guards for part in (flag, values[flag])))
    assert result.returncode == 0 and not result.stderr, result
    assert json.loads(result.stdout)['event'] == 'released', result
    assert git(env, 'rev-parse', 'refs/locks/state') != before


def release_with_stale_guard(base, flag):
    env, _receipt = held(base)
    before = snapshot(env)
    value = 'a-different-acquisition' if flag == '--acquisition' else before['root']
    result = run(env, 'sem', 'release', 'gpu', '--job', 'j', flag, value)
    assert result.returncode == 0 and not result.stderr, result
    row = json.loads(result.stdout)
    assert row['event'] == 'nothing' and row['reason'] == 'superseded', result
    assert snapshot(env) == before, 'a stale release guard changed the slot'


cases = []
for flag in ('--acquisition', '--record'):
    for which in ('different', 'matching'):
        cases.append((f'acquire {flag} {which}', acquire_with_guard, (flag, which)))
    cases.append((f'acquire {flag} before reading', acquire_refused_before_reading, (flag,)))
for guards in (('--acquisition',), ('--record',), ('--acquisition', '--record'), ('--record', '--acquisition')):
    cases.append((f'release {" ".join(guards)} matching', release_with_guards, (guards,)))
for flag in ('--acquisition', '--record'):
    cases.append((f'release {flag} stale', release_with_stale_guard, (flag,)))

failures = []
for label, case, args in cases:
    with tempfile.TemporaryDirectory(prefix='locks-sem-acquire-guard-') as tmp:
        try:
            case(Path(tmp), *args)
            print('PASS', label, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append((label, repr(error)))
            print('FAIL', *failures[-1], flush=True)

print(f'{len(cases) - len(failures)} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
