#!/usr/bin/env python3
"""Missing HOME must not crash or select a root-level default authority."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import json
import os
import tempfile

import jsonschema
from candidate import CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
BASE.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null')
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))


def git(cwd, *args):
    return subprocess.check_output(['git', '-C', str(cwd), *args], env=BASE,
                                   stderr=subprocess.PIPE, text=True, timeout=10).strip()


def inventory(base):
    return {str(p.relative_to(base)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in base.rglob('*') if p.is_file()}


def run(cwd, env, *args):
    return subprocess.run([CLI, *args], cwd=cwd, env=env, capture_output=True, text=True, timeout=10, check=False)


def exercise(base, layout, home, selector):
    subject = base / 'subject'
    subject.mkdir()
    cwd = subject
    if layout != 'outside':
        git(subject, 'init', '-q', '-b', 'main')
        if layout == 'linked':
            git(subject, '-c', 'user.name=test', '-c', 'user.email=test@example.invalid',
                'commit', '--allow-empty', '-qm', 'fixture')
            cwd = base / 'linked'
            git(subject, 'worktree', 'add', '-q', '-b', 'linked', str(cwd))
    # Enter a nested directory to also test the linked-worktree shared anchor.
    cwd = cwd / 'nested'
    cwd.mkdir()
    anchor = cwd if layout == 'outside' else subject
    env = dict(BASE)
    if home == 'unset':
        env.pop('HOME', None)
    elif home == 'empty':
        env['HOME'] = ''
    else:
        env['HOME'] = str(base / 'home')
        (base / 'home').mkdir()
    if selector == 'absolute':
        expected = base / 'explicit.git'
        env['GIT_LOCKS_STORE'] = str(expected)
    elif selector in ('relative', 'config'):
        expected = anchor / '.reservations/store.git'
        if selector == 'config':
            git(subject, 'config', 'locks.store', '.reservations/store.git')
        else:
            env['GIT_LOCKS_STORE'] = '.reservations/store.git'
    elif selector == 'self':
        env['GIT_LOCKS_STORE'] = 'self'
        expected = subject / '.git'
    elif selector == 'override':
        env['GIT_LOCKS_HOME'] = str(base / 'override')
        expected = base / 'override' / ('locks' + str(anchor))
    else:
        if selector == 'empty-override':
            env['GIT_LOCKS_HOME'] = ''
        expected = base / 'home/.git-stunts' / ('locks' + str(anchor))
    if home != 'valid' and selector in ('default', 'empty-override'):
        before = inventory(base)
        marker = base / 'command-ran'
        for args in (['store'], ['with', '--job', 'held', '--holder', 'alice',
                                'x.md', '--', 'touch', str(marker)]):
            result = run(cwd, env, *args)
            assert result.returncode == 2 and not result.stdout, result
            row = json.loads(result.stderr)
            VALIDATOR.validate(row)
            assert row['event'] == 'error' and row['reason'] == 'store-read', row
            assert 'HOME' in row['detail'], row
            assert inventory(base) == before, 'missing home modified the fixture'
            assert not marker.exists(), 'missing home launched a child'
        return
    selected = run(cwd, env, 'store')
    assert selected.returncode == 0 and not selected.stderr, selected
    row = json.loads(selected.stdout)
    VALIDATOR.validate(row)
    assert row['store'] == str(expected), (row, expected)
    claimed = run(cwd, env, 'claim', '--job', 'held', '--holder', 'alice', '--ttl', '300', 'x.md')
    assert claimed.returncode == 0 and not claimed.stderr, claimed
    VALIDATOR.validate(json.loads(claimed.stdout))
    # Read the state from a second working directory with an explicit authority.
    second_cwd = subject if selector == 'self' else base
    second = run(second_cwd, dict(env, GIT_LOCKS_STORE=str(expected)), 'show', '--job', 'held')
    assert second.returncode == 0 and not second.stderr, second
    row = json.loads(second.stdout)
    VALIDATOR.validate(row)
    assert row['job'] == 'held' and row['paths'] == ['x.md'], row


failures = []
checks = 0
for layout in ('outside', 'normal', 'linked'):
    selectors = ('default', 'empty-override', 'override', 'absolute', 'relative')
    if layout != 'outside':
        selectors += ('config', 'self')
    cases = [(home, selector) for home in ('unset', 'empty') for selector in selectors]
    cases += [('valid', 'default')]
    for home, selector in cases:
        with tempfile.TemporaryDirectory(prefix='locks-home-') as tmp:
            try:
                exercise(Path(tmp), layout, home, selector)
                checks += 1
                print('PASS', layout, home, selector, flush=True)
            except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
                failures.append((layout, home, selector, repr(error)))
                print('FAIL', *failures[-1], flush=True)

# git-stunts/locks#145: an argument error is reported before the store is discovered, created or read.
USAGE = subprocess.run([CLI, 'help'], cwd=ROOT, env=BASE, capture_output=True, text=True, check=True).stdout


def refusal(detail):
    return json.dumps({'event': 'error', 'reason': 'usage', 'detail': detail}, separators=(',', ':')) + '\n'


INTEGER_MAX = 2**63 - 1
CLOCK = 1000000
SECONDS_AVAILABLE = INTEGER_MAX - CLOCK
PAST_RANGE = SECONDS_AVAILABLE + 1
TTL_RANGE = refusal(f'--ttl exceeds the available expiry range ({SECONDS_AVAILABLE} seconds at this clock)')
WAIT_RANGE = refusal(f'--wait exceeds the available deadline range ({SECONDS_AVAILABLE} seconds at this clock)')
MALFORMED = (
    (['claim'], USAGE),
    (['claim', '--job', 'a', '--holder', 'b'], USAGE),
    (['sem'], USAGE),
    (['sem', 'acquire', 's'], USAGE),
    (['sem', 'create', 's'], refusal('--capacity is a decimal integer from 1 through 9223372036854775807')),
    (['with', '--job', 'a', '--holder', 'b', 'x.md'], USAGE),
    (['extend', '--job', 'a'], refusal('--ttl is a positive number of seconds')),
    (['release'], USAGE),
    (['show'], USAGE),
    (['ttl'], USAGE),
    (['check'], USAGE),
    (['sweep', 'extra'], USAGE),
    (['doctor', 'extra'], USAGE),
    (['batch', 'extra'], USAGE),
    (['store', 'extra'], USAGE),
    (['migrate'], refusal('migration requires stopped writers: git locks migrate --offline')),
    # Checks that planning made after the store was read, and that now run first (GIT_LOCKS_NOW=1000000).
    (['claim', '--job', 'a', '--holder', 'b', '/abs'], refusal('/abs: paths are repo-relative')),
    (['check', 'ok.md', '/abs'], refusal('/abs: paths are repo-relative')),
    (['extend', '--job', 'a', '--ttl', str(PAST_RANGE)], TTL_RANGE),
    (['sem', 'acquire', 's', '--job', 'a', '--holder', 'b', '--ttl', str(PAST_RANGE)], TTL_RANGE),
    (['sem', 'acquire', 's', '--job', 'a', '--holder', 'b', '--wait', str(PAST_RANGE)], WAIT_RANGE),
)
MALFORMED_BATCH = (
    ('absolute path', refusal('/abs: paths are repo-relative'), 'job: a\nholder: b\npaths:\n/abs\n'),
    ('expiry overflow', TTL_RANGE, f'job: a\nholder: b\nttl: {PAST_RANGE}\npaths:\nx.md\n'),
    ('invalid parent', refusal("parent id 'bad/parent' must match [A-Za-z0-9][A-Za-z0-9._-]*"),
     'job: a\nholder: b\nparent: bad/parent\npaths:\nx.md\n'),
)


def malformed(base, variable, args, expected, stdin=''):
    subject = base / 'subject'
    subject.mkdir()
    subprocess.run(['git', '-C', str(subject), 'init', '-q', '-b', 'main'], env=BASE, check=True)
    absent = base / 'absent'
    clock = base / 'clock'
    clock.write_text(str(CLOCK))
    env = dict(BASE, HOME=str(base / 'home'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_CLOCK=str(clock))
    env[variable] = str(absent)
    result = subprocess.run([CLI, *args], cwd=subject, env=env, input=stdin, capture_output=True, text=True, check=False)
    assert result.returncode == 2 and not result.stdout, result
    if Path(CLI).samefile(REFERENCE):
        assert result.stderr == expected, (result.stderr, expected)
    else:
        error = json.loads(result.stderr)
        assert error.get('event') == 'error' and error.get('reason') == 'usage', error
    assert not absent.exists(), f'{variable}: an argument error created {sorted(map(str, absent.rglob("*")))}'
    assert not (base / 'home').exists(), 'an argument error created the default store home'


cases = [(' '.join(args), args, expected, '') for args, expected in MALFORMED]
cases += [(f'batch: {label}', ['batch'], expected, stdin) for label, expected, stdin in MALFORMED_BATCH]
for variable in ('GIT_LOCKS_HOME', 'GIT_LOCKS_STORE'):
    for label, args, expected, stdin in cases:
        with tempfile.TemporaryDirectory(prefix='locks-args-') as tmp:
            try:
                malformed(Path(tmp), variable, args, expected, stdin)
                checks += 1
                print('PASS malformed', variable, label, flush=True)
            except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
                failures.append(('malformed', variable, label, repr(error)))
                print('FAIL', *failures[-1], flush=True)
print(f'home selection: {checks} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
