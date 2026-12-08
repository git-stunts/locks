#!/usr/bin/env python3
"""Exercise the frozen name grammar through the single-root Bash store."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import shutil
import tempfile

from candidate import CLI

STATE = 'refs/locks/state'
ENV = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
GIT = shutil.which('git')


def run(store, *args, status=0, writes=0):
    trace = store.with_suffix('.trace')
    trace.unlink(missing_ok=True)
    env = dict(ENV, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000',
               PATH=str(store.parent / 'git-shim') + os.pathsep + ENV['PATH'], REAL_GIT=GIT,
               PUBLICATION_TRACE=str(trace))
    result = subprocess.run([CLI, *args], env=env, text=True, capture_output=True, timeout=20, check=False)
    assert result.returncode == status, result
    publications = trace.read_text().splitlines() if trace.exists() else []
    assert len(publications) == writes, (args, publications)
    output, empty = (result.stderr, result.stdout) if status == 2 else (result.stdout, result.stderr)
    assert not empty and len(output.splitlines()) == 1, result
    return json.loads(output)


def git(store, *args):
    return subprocess.check_output([GIT, f'--git-dir={store}', *args], env=ENV, text=True).strip()


def claim(store, job, path, *options):
    row = run(store, 'claim', '--job', job, '--holder', 'worker', *options, path, writes=1)
    assert (row['event'], row['job']) == ('claimed', job), row
    return row


def job_names(store):
    for name in ('a..b', 'a.lock', 'a.', 'x' * 256):
        claim(store, name, 'held.md')
        assert run(store, 'show', '--job', name)['job'] == name
        assert claim(store, 'child', 'child.md', '--parent', name)['parent'] == name
        assert run(store, 'show', '--job', 'child')['parent'] == name
        assert run(store, 'release', '--job', 'child', writes=1)['event'] == 'released'
        row = run(store, 'release', '--job', name, writes=1)
        assert (row['event'], row['job']) == ('released', name), row
        print(f'PASS job and parent {name!r}: claim, show, release')


def semaphore_names(store):
    for name in ('a.lock', 'a..b'):
        row = run(store, 'sem', 'create', name, '--capacity', '1', writes=1)
        assert (row['event'], row['semaphore']) == ('created', name), row
        row = run(store, 'sem', 'acquire', name, '--job', 'slot', '--holder', 'worker', writes=1)
        assert (row['event'], row['semaphore']) == ('acquired', name), row
        row = run(store, 'sem', 'show', name)
        assert (row['semaphore'], [slot['job'] for slot in row['slots']]) == (name, ['slot']), row
        print(f'PASS semaphore {name!r}: create, acquire, show')


def refused_names(store):
    objects = ('cat-file', '--batch-all-objects', '--batch-check=%(objectname)')
    before_objects = git(store, *objects)
    for name in ('', '.a', '_a', '-a', 'a b', 'a/b', 'é'):
        commands = [
            ('claim', '--job', name, '--holder', 'worker', 'unused.md'),
            ('show', '--job', name),
            ('release', '--job', name),
            ('sem', 'create', name, '--capacity', '1'),
            ('sem', 'acquire', name, '--job', 'slot', '--holder', 'worker'),
            ('sem', 'show', name),
        ]
        # Bash reads an empty --parent as omitted under deliberate difference D8.
        if name:
            commands.append(('claim', '--job', 'child', '--holder', 'worker', '--parent', name, 'unused.md'))
        for args in commands:
            before = git(store, 'rev-parse', STATE)
            row = run(store, *args, status=2)
            if not name and row['event'] == 'usage':  # D1 permits a usage object for an empty required value.
                assert args[0] in ('claim', 'show', 'release'), (args, row)
            else:
                assert (row['event'], row['reason']) == ('error', 'usage'), (args, row)
                assert repr(name) in row['detail'], (args, row)
            assert git(store, 'rev-parse', STATE) == before, args
        print(f'PASS refused {name!r}: {len(commands)} invocations, one stderr line each, same state root')
    assert git(store, *objects) == before_objects, 'a refused name wrote a Git object'


def case_distinct(store, packed):
    claim(store, 'seed', 'seed.md')
    git(store, 'config', 'core.ignorecase', 'true')
    claim(store, 'Build', 'upper.md')
    if packed:
        upper_root = git(store, 'rev-parse', STATE)
        git(store, 'pack-refs', '--all')
        assert not (store / STATE).exists(), 'the root with Build must have only a packed ref'
        assert git(store, 'rev-parse', STATE) == upper_root
    claim(store, 'build', 'lower.md')
    root = git(store, 'rev-parse', STATE)
    for pack in (False, True):
        if pack:
            git(store, 'pack-refs', '--all')
            assert not (store / STATE).exists()
        assert git(store, 'rev-parse', STATE) == root
        for job, path in (('Build', 'upper.md'), ('build', 'lower.md')):
            row = run(store, 'show', '--job', job)
            assert (row['job'], row['paths']) == (job, [path]), row
    print(f'PASS Build/build with Build in a {"packed" if packed else "loose"} root, lookups before and after packing')


with tempfile.TemporaryDirectory(prefix='locks-name-grammar-') as tmp:
    base = Path(tmp)
    shim = base / 'git-shim'
    shim.mkdir()
    (shim / 'git').write_text('''#!/bin/sh
for arg do
    if [ "$arg" = "update-ref" ]; then
        echo update-ref >> "$PUBLICATION_TRACE"
        break
    fi
done
exec "$REAL_GIT" "$@"
''')
    (shim / 'git').chmod(0o755)
    store = base / 'names.git'
    job_names(store)
    semaphore_names(store)
    refused_names(store)
    case_distinct(base / 'loose.git', packed=False)
    case_distinct(base / 'packed.git', packed=True)
