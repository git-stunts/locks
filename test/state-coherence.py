#!/usr/bin/env python3
"""Black-box checks for the immutable state witness and fail-closed reads."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import json
import os
import select
import signal
import tempfile
from unittest import TestCase

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
ROOT_SCHEDULES = ('root-conflict', 'root-stale', 'root-sem-create')
FAMILY_SCHEDULES = ('family-child-wins', 'family-replacement-wins')

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--schedule', choices=(*ROOT_SCHEDULES, *FAMILY_SCHEDULES))
schedule = parser.parse_args().schedule


def await_ready(racer, ready):
    # The Linux worker can signal process exit without polling either the process or the FIFO.
    with os.fdopen(os.pidfd_open(racer.pid), 'rb') as exited:
        readable, _, _ = select.select([ready, exited], [], [])
    if ready not in readable:
        raise AssertionError(('racer exited before gate', racer.communicate()))
    assert ready.read(6) == b'ready\n'

with tempfile.TemporaryDirectory(prefix='locks-state-') as tmp:
    store = Path(tmp) / 'store.git'
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000', GIT_DEFAULT_HASH='sha1')

    def locks(*args, expected=0):
        result = subprocess.run([CLI, *args], cwd=tmp, env=env, text=True, capture_output=True, check=False)
        assert result.returncode == expected, (args, result.returncode, result.stdout, result.stderr)
        for line in (result.stdout + result.stderr).splitlines():
            VALIDATOR.validate(json.loads(line))
        if expected == 0:
            assert not result.stderr, (args, result.stderr)
        return result

    def git(*args, data=None):
        return subprocess.check_output(['git', f'--git-dir={store}', *args], input=data, text=True)

    def refs():
        return dict(line.split() for line in git('for-each-ref', '--format=%(refname) %(objectname)', 'refs/locks/').splitlines())

    def state():
        current = refs()
        assert len(current) == 1 and 'refs/locks/state' in current, current
        oid = current['refs/locks/state']
        assert git('cat-file', '-t', oid).strip() == 'tree'
        observed = {}
        for line in git('ls-tree', '-r', oid).splitlines():
            metadata, path = line.split('\t')
            mode, kind, value = metadata.split()
            assert (mode, kind) == ('100644', 'blob')
            observed[path] = value
        return oid, observed

    def witness():
        return state()[0]

    def competing_publication(action, compete):
        observed = witness()
        gate = Path(tmp) / 'publication-gate'
        ready = gate.with_suffix('.ready')
        os.mkfifo(ready)
        racer_env = dict(env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate))
        racer = subprocess.Popen([CLI, *action], cwd=tmp, env=racer_env, text=True,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        try:
            # A replan can announce another pass on this same FIFO.
            with os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0) as events:
                await_ready(racer, events)
                assert witness() == observed, 'the paused writer published before its gate opened'
                locks(*compete)
                competing = state()
                assert competing[0] != observed, 'the competing writer did not advance the root'
                gate.touch()
                stdout, stderr = racer.communicate()
        finally:
            if racer.poll() is None:
                os.killpg(racer.pid, signal.SIGKILL)
                racer.wait()
            ready.unlink()
            gate.unlink(missing_ok=True)
        return competing, subprocess.CompletedProcess(action, racer.returncode, stdout, stderr)

    def root_schedule(name, index):
        conflict = name == 'root-conflict'
        create_sem = name == 'root-sem-create'
        path = f'race-{index}.md'
        winner_path = path if conflict else f'other-{index}.md'
        action = ('sem', 'create', 'new-sem', '--capacity', '1') if create_sem else (
            'claim', '--job', f'a{index}', '--holder', 'alice', path)
        competing, result = competing_publication(action, ('claim', '--job', f'b{index}', '--holder', 'bob', winner_path))
        final = state()
        if conflict:
            assert not result.stdout, result
            refusal = json.loads(result.stderr)
            VALIDATOR.validate(refusal)
            assert (refusal['event'], refusal['path'], refusal['holder'], refusal['job']) == (
                'refused', path, 'bob', f'b{index}'), refusal
            assert final == competing, 'the stale writer replaced the competing root'
        else:
            winner_entries = (f'jobs/b{index}', 'paths/' + git('hash-object', '--stdin', data=winner_path).strip())
            assert all(final[1].get(key) == competing[1][key] for key in winner_entries), 'the replan lost the competing claim'
            assert final[0] != competing[0], 'the replanned writer did not publish'
        if name == 'root-stale':
            job = f'a{index}'
            path_key = 'paths/' + git('hash-object', '--stdin', data=path).strip()

            def check_owner(entries):
                owner = entries[f'jobs/{job}']
                assert entries.get(path_key) == owner, (path_key, owner, entries)
                header, paths = git('cat-file', 'blob', owner).split('\npaths:\n', 1)
                assert f'job: {job}' in header.splitlines() and path in paths.splitlines(), (header, paths)

            with TestCase().assertRaises(AssertionError):
                check_owner({f'jobs/{job}': 'one', path_key: 'two'})
            check_owner(final[1])
        assert result.returncode == (1 if conflict else 0), result
        jobs = {row['job'] for row in map(json.loads, locks('list').stdout.splitlines())}
        assert f'b{index}' in jobs
        if create_sem:
            locks('sem', 'show', 'new-sem')
        else:
            assert (f'a{index}' in jobs) == (not conflict)

    def family_schedule(name):
        parent = ('claim', '--job', 'P', '--holder', 'alice', 'p.md')
        replacement = ('claim', '--job', 'P', '--holder', 'bob', 'p.md')
        child = ('claim', '--job', 'C', '--holder', 'alice', '--parent', 'P', 'c.md')
        original = json.loads(locks(*parent).stdout)['acquisition']
        child_wins = name == 'family-child-wins'
        competing, result = competing_publication(replacement if child_wins else child, child if child_wins else replacement)
        assert state() == competing, 'the refused family writer changed the competing root'
        assert result.returncode == 1 and not result.stdout, result
        refusal = json.loads(result.stderr)
        VALIDATOR.validate(refusal)
        assert (refusal['event'], refusal['reason'], refusal['parent']) == ('refused', 'parent', 'P'), refusal
        assert (refusal['job'], refusal['detail']) == (('P', 'descendants') if child_wins else ('C', 'holder')), refusal
        published_parent = json.loads(locks('show', '--job', 'P').stdout)
        if child_wins:
            assert (published_parent['holder'], published_parent['acquisition']) == ('alice', original), published_parent
            published_child = json.loads(locks('show', '--job', 'C').stdout)
            assert (published_child['holder'], published_child['parent']) == ('alice', 'P'), published_child
        else:
            assert published_parent['holder'] == 'bob' and published_parent['acquisition'] != original, published_parent
            locks('show', '--job', 'C', expected=1)
        diagnosis = json.loads(locks('doctor').stdout)
        assert diagnosis['healthy'] and diagnosis['findings'] == 0, diagnosis
        locks('release', '--job', 'P', '--acquisition', published_parent['acquisition'])
        assert not any(key.startswith(('jobs/', 'paths/')) for key in state()[1])

    def run_schedule(name, *, seed=False):
        try:
            if name in ROOT_SCHEDULES:
                if seed:
                    locks('claim', '--job', 'seed', '--holder', 'alice', 'seed.md')
                root_schedule(name, ROOT_SCHEDULES.index(name))
            else:
                family_schedule(name)
        except Exception as error:
            print('FAIL', name, error, flush=True)
            raise
        print('PASS', name, flush=True)

    if schedule is not None:
        run_schedule(schedule, seed=True)
        raise SystemExit(0)

    locks('claim', '--job', 'parent', '--holder', 'alice', 'src/a.md')
    first = witness()
    locks('claim', '--job', 'child', '--holder', 'alice', '--parent', 'parent', 'src/b.md')
    assert witness() != first
    locks('extend', '--job', 'parent', '--ttl', '500')
    witness()
    locks('sem', 'create', 'gpu', '--capacity', '1')
    witness()
    locks('sem', 'acquire', 'gpu', '--job', 'slot', '--holder', 'bob')
    witness()
    locks('sem', 'release', 'gpu', '--job', 'slot')
    witness()
    locks('sem', 'delete', 'gpu')
    witness()
    locks('release', '--job', 'parent')
    witness()
    assert not any(key.startswith(('jobs/', 'paths/', 'sem/')) for key in state()[1])

    # Git shares an unchanged semaphore subtree while path reservations change.
    locks('sem', 'create', 'gpu', '--capacity', '1')
    subtree = git('rev-parse', 'refs/locks/state:sem').strip()
    locks('claim', '--job', 'held', '--holder', 'alice', 'folder/child.md')
    assert git('rev-parse', 'refs/locks/state:sem').strip() == subtree
    assert git('ls-tree', '-r', first), 'an older root still identifies its entire immutable state'

    # Two plans from one root: conflicting claims cannot both win; independent
    # ones must replan and preserve both updates. No timing-based race guesses.
    for root_name in ROOT_SCHEDULES:
        run_schedule(root_name)

    # A legacy store cannot be silently imported from a potentially torn scan.
    root, current = state()
    git('update-ref', 'refs/locks/jobs/legacy', current['jobs/b0'])
    for command in (('check', 'elsewhere'), ('claim', '--job', 'x', '--holder', 'x', 'elsewhere'), ('doctor',)):
        result = locks(*command, expected=2)
        assert not result.stdout and json.loads(result.stderr)['reason'] == 'store-read'
    assert git('rev-parse', 'refs/locks/state').strip() == root
    git('update-ref', '-d', 'refs/locks/jobs/legacy')
    git('update-ref', 'refs/locks/state', current['jobs/b0'])
    result = locks('check', 'elsewhere', expected=2)
    assert json.loads(result.stderr)['reason'] == 'store-read'
    git('update-ref', 'refs/locks/state', root)
    locks('doctor')
    # Downgrade a stopped isolated fixture to the historical per-ref layout,
    # then migrate explicitly. The import must preserve every object identity.
    old_root, old_entries = state()
    for name, oid in old_entries.items():
        git('update-ref', 'refs/locks/' + name, oid)
    git('update-ref', '-d', 'refs/locks/state')
    locks('migrate', expected=2)
    assert 'refs/locks/state' not in refs()
    imported = json.loads(locks('migrate', '--offline').stdout)
    assert imported['entries'] == len(old_entries)
    assert state() == (old_root, old_entries)
    assert json.loads(locks('migrate', '--offline').stdout) == imported
    locks('doctor')
    print('PASS offline migration preserved object identity', flush=True)
    # A symbolic authority must never redirect writes into an unrelated ref.
    git('update-ref', 'refs/private/other', old_root)
    git('symbolic-ref', 'refs/locks/state', 'refs/private/other')
    result = locks('claim', '--job', 'redirected', '--holder', 'alice', 'bad.md', expected=2)
    assert json.loads(result.stderr)['reason'] == 'store-read'
    assert git('rev-parse', 'refs/private/other').strip() == old_root
    git('update-ref', '--no-deref', 'refs/locks/state', old_root)
    git('update-ref', '-d', 'refs/private/other')

    # An unavailable scratch directory now prevents validating path identity
    # before planning. It must emit a structured read error and preserve authority.
    result = subprocess.run([CLI, 'claim', '--job', 'failed', '--holder', 'alice', 'failed.md'],
                            cwd=tmp, env=dict(env, TMPDIR=str(Path(tmp) / 'missing-dir')),
                            text=True, capture_output=True, check=False)
    assert result.returncode == 2 and not result.stdout, result
    error = json.loads(result.stderr)
    VALIDATOR.validate(error)
    assert error['reason'] == 'store-read'
    assert state() == (old_root, old_entries)

    # Make scratch unwritable after snapshot validation, so the private index
    # still has an independent, real-filesystem write-failure regression.
    scratch = Path(tmp) / 'index-scratch'
    scratch.mkdir()
    gate = Path(tmp) / 'index-gate'
    ready = gate.with_suffix('.ready')
    os.mkfifo(ready)
    racer = subprocess.Popen([CLI, 'claim', '--job', 'failed-index', '--holder', 'alice', 'failed.md'],
                             cwd=tmp, env=dict(env, TMPDIR=str(scratch), GIT_LOCKS_PAUSE_AFTER_READ=str(gate)),
                             text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        with os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0) as events:
            await_ready(racer, events)
            scratch.chmod(0o555)
            gate.touch()
            out, err = racer.communicate()
        assert racer.returncode == 2 and not out, (out, err)
        error = json.loads(err)
        VALIDATOR.validate(error)
        assert error['reason'] == 'store-write', error
        assert state() == (old_root, old_entries)
    finally:
        scratch.chmod(0o755)
        if racer.poll() is None:
            os.killpg(racer.pid, signal.SIGKILL)
            racer.wait()

    # Tree reachability, not loose-object grace, retains current records.
    git('gc', '--prune=now')
    locks('doctor')
    assert state() == (old_root, old_entries)

    assert len(state()[0]) == 40
    print('PASS SHA-1 state publication', flush=True)

    # Git's other supported object format needs the same publication/deletion
    # behavior; a hard-coded forty-zero index deletion is not sufficient.
    store = Path(tmp) / 'sha256.git'
    subprocess.run(['git', 'init', '-q', '--bare', '--object-format=sha256', str(store)], check=True)
    env['GIT_LOCKS_STORE'] = str(store)
    locks('claim', '--job', 'sha', '--holder', 'alice', 'x.md')
    assert len(state()[0]) == 64
    locks('release', '--job', 'sha')
    assert not state()[1]

    # Tree keys preserve distinct job names even on a case-insensitive host.
    git('config', 'core.ignorecase', 'true')
    locks('claim', '--job', 'Case', '--holder', 'alice', 'one.md')
    locks('claim', '--job', 'case', '--holder', 'bob', 'two.md')
    assert set(state()[1]) >= {'jobs/Case', 'jobs/case'}
    locks('doctor')
    print('PASS SHA-256 state publication', flush=True)
print('state root: writers, structural sharing, conflicting/disjoint races, legacy and type refusal passed')
