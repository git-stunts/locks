#!/usr/bin/env python3
"""Each sem verb refuses every option its documented synopsis does not list (#188)."""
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

# The options of the shared sem option loop, each with a value the verbs that accept it would take.
# --record needs a valid object ID; the store supplies one at run time.
VALUES = {'--job': 'k', '--holder': 'bob', '--ttl': '5', '--wait': '0', '--capacity': '2',
          '--record': None, '--acquisition': 'some-acquisition'}

# What the documented synopses in docs/usage.md do not list, per verb.
REFUSED = {
    'create': ('--job', '--holder', '--ttl', '--wait', '--record', '--acquisition'),
    'show': ('--job', '--holder', '--ttl', '--wait', '--record', '--acquisition'),
    'delete': ('--job', '--holder', '--ttl', '--wait', '--record', '--acquisition'),
    'release': ('--holder', '--ttl', '--wait', '--capacity'),
    'acquire': ('--capacity',),
}


def run(env, *args):
    result = subprocess.run([CLI, *args], env=env, cwd=env['HOME'], capture_output=True, text=True, check=False)
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def git(env, *args):
    return subprocess.check_output(['git', '--git-dir=' + env['GIT_LOCKS_STORE'], *args], text=True).strip()


def refs(env):
    return git(env, 'for-each-ref', '--format=%(refname) %(objectname)')


def ok(result):
    assert result.returncode == 0 and not result.stderr, result
    return json.loads(result.stdout.splitlines()[-1]) if result.stdout else None


def store(base):
    """Semaphore gpu (capacity 2) with one live slot for job j, and semaphore idle with none, at a fake time."""
    env = dict(BASE, HOME=str(base), GIT_LOCKS_STORE=str(base / 'store.git'),
               GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000', LC_ALL='C')
    ok(run(env, 'sem', 'create', 'gpu', '--capacity', '2'))
    ok(run(env, 'sem', 'create', 'idle', '--capacity', '1'))
    receipt = ok(run(env, 'sem', 'acquire', 'gpu', '--job', 'j', '--holder', 'alice', '--ttl', '300'))
    return env, receipt


def base_args(verb):
    """A documented invocation of verb that would change the store (except show) if it ran."""
    return {
        'create': ['fresh', '--capacity', '1'],
        'show': ['gpu'],
        'delete': ['idle'],
        'release': ['gpu', '--job', 'j'],
        'acquire': ['gpu', '--job', 'k', '--holder', 'bob'],
    }[verb]


def refused(result, flag):
    assert result.returncode == 2 and not result.stdout, result
    lines = result.stderr.splitlines()
    assert len(lines) == 1, result
    error = json.loads(lines[0])
    assert error['event'] == 'error' and error['reason'] == 'usage', result
    assert flag in error['detail'], result


def verb_refuses(base, verb, flag):
    env, receipt = store(base)
    value = VALUES[flag] if flag != '--record' else receipt['record']
    name, *rest = base_args(verb)
    before = refs(env)
    # The option is refused after the documented options and before them.
    refused(run(env, 'sem', verb, name, *rest, flag, value), flag)
    assert refs(env) == before, f'a refused sem {verb} changed a ref'
    refused(run(env, 'sem', verb, name, flag, value, *rest), flag)
    assert refs(env) == before, f'a refused sem {verb} changed a ref'
    # The refusal comes from option parsing, before the semaphore is read: an absent
    # semaphore would otherwise be exit 1 "missing" (create would succeed).
    refused(run(env, 'sem', verb, 'absent', *rest, flag, value), flag)
    assert refs(env) == before, f'a refused sem {verb} changed a ref'


def documented_forms(base):
    """Every form in the docs/usage.md semaphore table still succeeds."""
    env, receipt = store(base)
    ok(run(env, 'sem', 'create', 'fresh', '--capacity', '3'))
    ok(run(env, 'sem', 'acquire', 'fresh', '--job', 'a', '--holder', 'alice'))
    ok(run(env, 'sem', 'acquire', 'fresh', '--job', 'b', '--holder', 'bob', '--ttl', '60'))
    ok(run(env, 'sem', 'acquire', 'fresh', '--job', 'c', '--holder', 'carol', '--ttl', '60', '--wait', '0'))
    ok(run(env, 'sem', 'acquire', 'fresh', '--wait', '0', '--job', 'c', '--holder', 'carol'))
    show = ok(run(env, 'sem', 'show', 'fresh'))
    assert show['live'] == 3, show
    assert len(run(env, 'sem', 'list').stdout.splitlines()) == 3
    slots = {slot['job']: slot for slot in show['slots']}
    assert ok(run(env, 'sem', 'release', 'fresh', '--job', 'a'))['event'] == 'released'
    assert ok(run(env, 'sem', 'release', 'fresh', '--job', 'b', '--record', slots['b']['record']))['event'] == 'released'
    assert ok(run(env, 'sem', 'release', 'fresh', '--job', 'c', '--acquisition', slots['c']['acquisition'],
                  '--record', slots['c']['record']))['event'] == 'released'
    assert ok(run(env, 'sem', 'release', 'gpu', '--job', 'j', '--record', receipt['record'],
                  '--acquisition', receipt['acquisition']))['event'] == 'released'
    for name in ('fresh', 'gpu', 'idle'):
        assert ok(run(env, 'sem', 'delete', name))['event'] == 'deleted'
    assert not run(env, 'sem', 'list').stdout


cases = []
for verb, flags in REFUSED.items():
    for flag in flags:
        cases.append((f'sem {verb} refuses {flag}', verb_refuses, (verb, flag)))
cases.append(('documented forms succeed', documented_forms, ()))

failures = []
for label, case, args in cases:
    with tempfile.TemporaryDirectory(prefix='locks-sem-verb-options-') as tmp:
        try:
            case(Path(tmp), *args)
            print('PASS', label, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append((label, repr(error)))
            print('FAIL', *failures[-1], flush=True)

print(f'{len(cases) - len(failures)} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
