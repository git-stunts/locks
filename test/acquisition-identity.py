#!/usr/bin/env python3
"""Acquisition identities survive record rewrites and fence superseded owners."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import json
import os
import stat
import tempfile
import unicodedata

from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}


def exercise(directory, kind, identity):
    store = directory / 'store.git'
    env = dict(BASE, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000')
    git_env = dict(BASE, GIT_INDEX_FILE=str(directory / 'index'))

    def git(*args, data=None):
        return subprocess.check_output(['git', '--git-dir=' + str(store), *args],
                                       input=data, env=git_env)

    def locks(*args):
        result = subprocess.run([CLI, *args], env=env,
                                capture_output=True, text=True, check=False)
        assert result.returncode == 0 and not result.stderr, (args, result)
        return [json.loads(line) for line in result.stdout.splitlines()]

    def root():
        return git('rev-parse', 'refs/locks/state').decode().strip()

    if kind == 'path':
        receipt = locks('claim', '--job', 'owner', '--holder', 'alice', 'held')[0]
        release = ['release', '--job', 'owner']
    else:
        locks('sem', 'create', 'gpu', '--capacity', '1')
        receipt = locks('sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice')[0]
        release = ['sem', 'release', 'gpu', '--job', 'owner']
    before = root()
    original = git('cat-file', 'blob', receipt['record'])
    marker = ('acquisition: ' + receipt['acquisition']).encode()
    assert original.count(marker) == 1
    rewritten = original.replace(marker, ('acquisition: ' + identity).encode('utf-8'))
    record = git('hash-object', '-w', '--stdin', data=rewritten).decode().strip()
    git('read-tree', before)
    for entry in git('ls-tree', '-r', before).decode().splitlines():
        metadata, name = entry.split('\t')
        if metadata.split()[2] == receipt['record']:
            git('update-index', '--cacheinfo', '100644', record, name)
    synthetic = git('write-tree').decode().strip()
    git('update-ref', 'refs/locks/state', synthetic, before)
    locks('doctor')

    # Convert only this stopped, isolated fixture to the legacy ref layout.
    for entry in git('ls-tree', '-r', synthetic).decode().splitlines():
        metadata, name = entry.split('\t')
        git('update-ref', 'refs/locks/' + name, metadata.split()[2])
    git('update-ref', '-d', 'refs/locks/state', synthetic)
    locks('migrate', '--offline')
    assert root() == synthetic, 'migration changed opaque identity or any other object'
    mismatches = [identity + '-other']
    normalized = unicodedata.normalize('NFC', identity)
    if normalized != identity:
        mismatches.append(normalized)
    if kind == 'path':
        # Renewal compares the stored identity too; a glob-shaped stored value must stay literal.
        for mismatch in mismatches:
            refused = subprocess.run([CLI, 'extend', '--job', 'owner', '--acquisition',
                                      mismatch, '--ttl', '600'], env=env, capture_output=True, text=True,
                                     check=False)
            assert refused.returncode == 1 and not refused.stdout, (mismatch, refused)
            assert json.loads(refused.stderr)['reason'] == 'superseded', (mismatch, refused)
            assert root() == synthetic, 'a stale renewal changed authority'
        locks('extend', '--job', 'owner', '--acquisition', identity, '--ttl', '600')
        current = locks('show', '--job', 'owner')[0]
    else:
        current = locks('sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice', '--ttl', '600')[0]
    assert current['acquisition'] == identity
    assert current['record'] != record, 'renewal fixture must change the record version'
    renewed = root()
    stale = locks(*release, '--record', record, '--acquisition', identity)[0]
    assert stale['reason'] == 'superseded' and root() == renewed
    for mismatch in mismatches:
        stale = locks(*release, '--acquisition', mismatch)[0]
        assert stale['reason'] == 'superseded' and root() == renewed
    assert locks(*release, '--acquisition', identity)[0]['event'] == 'released'
    assert root() != renewed
    locks('doctor')


def opaque_identities():
    # Glob-shaped stored identities: semaphore release and renewal put the stored value on the
    # pattern side of their comparisons, so '*-other' must not match a stored '*' or '?*'.
    for kind in ('path', 'semaphore'):
        for identity in ('*', '?*', 'opaque-legacy-owner', 'owner-e\u0301-雪'):
            with tempfile.TemporaryDirectory(prefix='locks-opaque-identity-') as temporary:
                exercise(Path(temporary), kind, identity)
            print('PASS', kind, repr(identity), flush=True)
    print('opaque acquisition identity: 8 migration/rewrite/release cases passed')


def fixture(directory, kind):
    """Return a runner, a Git helper and the receipt of one live reservation."""
    store = directory / 'store.git'
    env = dict(BASE, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000')
    git_env = dict(BASE, GIT_INDEX_FILE=str(directory / 'index'))

    def git(*args, data=None):
        return subprocess.check_output(['git', '--git-dir=' + str(store), *args],
                                       input=data, env=git_env)

    def run(*args, now=None):
        clock = env if now is None else dict(env, GIT_LOCKS_NOW=str(now))
        return subprocess.run([CLI, *args], env=clock,
                              capture_output=True, check=False)

    if kind == 'path':
        result = run('claim', '--job', 'owner', '--holder', 'alice', 'held')
    else:
        assert run('sem', 'create', 'gpu', '--capacity', '1').returncode == 0
        result = run('sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice')
    assert result.returncode == 0 and not result.stderr, result
    return run, git, json.loads(result.stdout)


def stale_acquisition(directory):
    """An expired owner cannot release or renew its live replacement."""
    run, git, old = fixture(directory, 'path')
    old_root = git('rev-parse', 'refs/locks/state')
    expiry = old['expires']
    expired = run('check', 'held', now=expiry)
    assert expired.returncode == 0 and not expired.stderr, expired
    assert json.loads(expired.stdout) == {
        'path': 'held', 'state': 'expired', 'holder': 'alice', 'job': 'owner',
        'expires': expiry, 'remaining': 0,
    }, expired
    assert git('rev-parse', 'refs/locks/state') == old_root, expired

    acquired = run('claim', '--job', 'owner', '--holder', 'bob', '--ttl', '60', 'held', now=expiry)
    assert acquired.returncode == 0 and not acquired.stderr, acquired
    replacement = json.loads(acquired.stdout)
    assert replacement == {
        'event': 'claimed', 'job': 'owner', 'holder': 'bob', 'paths': ['held'],
        'claimed': expiry, 'expires': expiry + 60,
        'record': replacement['record'], 'acquisition': replacement['acquisition'],
    }, replacement
    assert replacement['acquisition'] != old['acquisition'], replacement
    assert replacement['record'] != old['record'], replacement
    replacement_root = git('rev-parse', 'refs/locks/state')
    assert replacement_root != old_root, replacement
    replacement_record = (replacement['record'] + '\n').encode()
    assert git('rev-parse', 'refs/locks/state:jobs/owner') == replacement_record, replacement

    for operation, options in (('release', ()), ('extend', ('--ttl', '120'))):
        stale = run(operation, '--job', 'owner', '--acquisition', old['acquisition'],
                    *options, now=expiry)
        assert git('rev-parse', 'refs/locks/state') == replacement_root, (
            operation, 'stale acquisition changed the replacement root', stale)
        assert git('rev-parse', 'refs/locks/state:jobs/owner') == replacement_record, (operation, stale)
        if operation == 'release':
            assert stale.returncode == 0 and not stale.stderr, stale
            assert json.loads(stale.stdout) == {
                'event': 'nothing', 'job': 'owner', 'reason': 'superseded',
            }, stale
        else:
            assert stale.returncode == 1 and not stale.stdout, stale
            assert json.loads(stale.stderr) == {
                'event': 'refused', 'job': 'owner', 'reason': 'superseded',
            }, stale


def stored_acquisition(directory, kind, raw):
    """An invalid stored acquisition fails ordinary operations closed; doctor still reports it."""
    run, git, receipt = fixture(directory, kind)
    before = git('rev-parse', 'refs/locks/state').decode().strip()
    original = git('cat-file', 'blob', receipt['record'])
    marker = b'acquisition: ' + receipt['acquisition'].encode()
    assert original.count(marker) == 1
    record = git('hash-object', '-w', '--stdin',
                 data=original.replace(marker, b'acquisition: ' + raw)).decode().strip()
    git('read-tree', before)
    for entry in git('ls-tree', '-r', before).decode().splitlines():
        metadata, name = entry.split('\t')
        if metadata.split()[2] == receipt['record']:
            git('update-index', '--cacheinfo', '100644', record, name)
    damaged = git('write-tree').decode().strip()
    git('update-ref', 'refs/locks/state', damaged, before)
    if kind == 'path':
        commands = [['check', 'held'], ['list'], ['show', '--job', 'owner'], ['release', '--job', 'owner'],
                    ['release', '--job', 'owner', '--acquisition', receipt['acquisition']],
                    ['extend', '--job', 'owner', '--ttl', '60'], ['claim', '--job', 'other', '--holder', 'bob', 'free']]
    else:
        commands = [['sem', 'show', 'gpu'], ['sem', 'release', 'gpu', '--job', 'owner'],
                    ['sem', 'release', 'gpu', '--job', 'owner', '--acquisition', receipt['acquisition']],
                    ['sem', 'acquire', 'gpu', '--job', 'owner', '--holder', 'alice'],
                    ['sem', 'acquire', 'gpu', '--job', 'other', '--holder', 'bob']]
    for args in commands:
        result = run(*args)
        assert result.returncode == 2 and not result.stdout, (args, result)
        error = json.loads(result.stderr.decode('utf-8').splitlines()[0])
        assert error['event'] == 'error' and error['reason'] == 'store-read', (args, error)
        assert git('rev-parse', 'refs/locks/state').decode().strip() == damaged, args
    doctor = run('doctor')
    if b'\0' in raw:
        # NUL is refused by the byte-validating decoder before any record is interpreted.
        assert doctor.returncode == 2 and not doctor.stdout, doctor
        assert json.loads(doctor.stderr)['reason'] == 'store-read', doctor
    else:
        assert doctor.returncode == 1 and not doctor.stderr, doctor
        finding = 'record-decodes' if kind == 'path' else 'sem-record'
        checks = [json.loads(line)['check'] for line in doctor.stdout.decode('utf-8').splitlines()
                  if json.loads(line).get('check')]
        assert finding in checks, (finding, doctor)
    assert git('rev-parse', 'refs/locks/state').decode().strip() == damaged


def renewal_guards(directory):
    """Renewal refuses malformed guards before mutation and keeps its absence result for well-formed ones."""
    run, git, receipt = fixture(directory, 'path')
    before = git('rev-parse', 'refs/locks/state').decode().strip()
    for bad in (b'', b'bad\nvalue', b'bad\rvalue', b'bad-\x80'):
        result = run('extend', '--job', 'owner', '--ttl', '60', '--acquisition', bad)
        assert result.returncode == 2 and not result.stdout, (bad, result)
        assert json.loads(result.stderr)['reason'] == 'usage', (bad, result)
    unguarded = run('extend', '--job', 'missing', '--ttl', '60')
    guarded = run('extend', '--job', 'missing', '--ttl', '60', '--acquisition', receipt['acquisition'])
    assert unguarded.returncode != 0, unguarded
    assert (guarded.returncode, guarded.stdout, guarded.stderr) == \
        (unguarded.returncode, unguarded.stdout, unguarded.stderr), (guarded, unguarded)
    assert git('rev-parse', 'refs/locks/state').decode().strip() == before


def acquisition_guards():
    cases = 0
    for kind in ('path', 'semaphore'):
        for raw in (b'', b'bad\rvalue', b'bad-\x80', b'nu\0l'):
            with tempfile.TemporaryDirectory(prefix='locks-stored-acquisition-') as temporary:
                stored_acquisition(Path(temporary), kind, raw)
            cases += 1
            print('PASS stored acquisition', kind, repr(raw), flush=True)
    with tempfile.TemporaryDirectory(prefix='locks-renewal-guard-') as temporary:
        renewal_guards(Path(temporary))
    cases += 1
    print('PASS renewal guards', flush=True)
    print(f'acquisition guard contract: {cases} stored-authority/renewal cases passed')


def store_tree(store):
    """Record entry types, permissions, file bytes and symlink targets."""
    entries = {}
    for directory, dirs, files in os.walk(store, followlinks=False):
        for name in dirs + files:
            path = Path(directory) / name
            mode = path.lstat().st_mode
            contents = None
            if stat.S_ISREG(mode):
                contents = path.read_bytes()
            elif stat.S_ISLNK(mode):
                contents = os.readlink(path)
            entries[path.relative_to(store)] = (mode, contents)
    return entries


def legacy_migration(directory, kind):
    """migrate --offline names the old-client repair route for a pre-0.3.1 record and writes nothing."""
    run, git, receipt = fixture(directory, kind)
    store = directory / 'store.git'
    before = git('rev-parse', 'refs/locks/state').decode().strip()
    original = git('cat-file', 'blob', receipt['record'])
    marker = b'acquisition: ' + receipt['acquisition'].encode() + b'\n'
    assert original.count(marker) == 1
    # A synthetic 0.3.0 record: identical except that it has no acquisition line.
    legacy = git('hash-object', '-w', '--stdin', data=original.replace(marker, b'')).decode().strip()
    # The per-ref layout such a client wrote: one ref per state entry and no root.
    for entry in git('ls-tree', '-r', before).decode().splitlines():
        metadata, name = entry.split('\t')
        oid = metadata.split()[2]
        git('update-ref', 'refs/locks/' + name, legacy if oid == receipt['record'] else oid)
    git('update-ref', '-d', 'refs/locks/state', before)
    before_entries = store_tree(store)
    result = run('migrate', '--offline')
    assert result.returncode == 2 and not result.stdout, result
    error = json.loads(result.stderr)
    assert error['event'] == 'error' and error['reason'] == 'store-read', error
    hint = 'legacy state is unhealthy; repair with the old client before migration: '
    assert error['detail'].startswith(hint), error
    findings = [json.loads(line) for line in error['detail'][len(hint):].splitlines()]
    check = 'record-decodes' if kind == 'path' else 'sem-record'
    assert any(item.get('check') == check and legacy in item['detail'] and
               item['detail'].endswith(': invalid acquisition') for item in findings), findings
    assert findings[-1]['event'] == 'doctor' and findings[-1]['healthy'] is False, findings
    assert store_tree(store) == before_entries, 'a refused migration wrote to the store'


def root_migration(directory, kind):
    """A root store with a record lacking acquisition is refused without sending users to an old client."""
    run, git, receipt = fixture(directory, kind)
    store = directory / 'store.git'
    before = git('rev-parse', 'refs/locks/state').decode().strip()
    original = git('cat-file', 'blob', receipt['record'])
    marker = b'acquisition: ' + receipt['acquisition'].encode() + b'\n'
    assert original.count(marker) == 1
    legacy = git('hash-object', '-w', '--stdin', data=original.replace(marker, b'')).decode().strip()
    git('read-tree', before)
    for entry in git('ls-tree', '-r', before).decode().splitlines():
        metadata, name = entry.split('\t')
        if metadata.split()[2] == receipt['record']:
            git('update-index', '--cacheinfo', '100644', legacy, name)
    damaged = git('write-tree').decode().strip()
    git('update-ref', 'refs/locks/state', damaged, before)
    before_entries = store_tree(store)
    result = run('migrate', '--offline')
    assert result.returncode == 2 and not result.stdout, result
    error = json.loads(result.stderr)
    assert error['event'] == 'error' and error['reason'] == 'store-read', error
    # Clients 0.3.0 to 0.7.x reject a root store, so the old-client route does not apply.
    assert 'old client' not in error['detail'], error
    hint = 'state is unhealthy; run git locks doctor, then git locks recover --offline --backup <dir>, or restore the store: '
    assert error['detail'].startswith(hint), error
    findings = [json.loads(line) for line in error['detail'][len(hint):].splitlines()]
    check = 'record-decodes' if kind == 'path' else 'sem-record'
    assert any(item.get('check') == check and legacy in item['detail'] and
               item['detail'].endswith(': invalid acquisition') for item in findings), findings
    assert store_tree(store) == before_entries, 'a refused migration wrote to the store'
    assert git('rev-parse', 'refs/locks/state').decode().strip() == damaged


def migration_hints():
    for kind in ('path', 'semaphore'):
        with tempfile.TemporaryDirectory(prefix='locks-legacy-migration-') as temporary:
            legacy_migration(Path(temporary), kind)
        print('PASS legacy migration hint', kind, flush=True)
        with tempfile.TemporaryDirectory(prefix='locks-root-migration-') as temporary:
            root_migration(Path(temporary), kind)
        print('PASS root migration hint', kind, flush=True)
    print('migration hints: 4 legacy and root store cases passed')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--case', choices=('stale-acquisition',), help='run only the named schedule')
    if parser.parse_args().case is None:
        opaque_identities()
        acquisition_guards()
        migration_hints()
    with tempfile.TemporaryDirectory(prefix='locks-stale-acquisition-') as temporary:
        stale_acquisition(Path(temporary))
    print('PASS stale-acquisition', flush=True)


if __name__ == '__main__':
    main()
