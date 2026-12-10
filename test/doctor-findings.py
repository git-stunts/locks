#!/usr/bin/env python3
"""Doctor must distinguish an unreadable record from a proven index defect, and report a finding exactly when the
writers refuse a root with a bare sem/meta or sem/gen entry (#213)."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import tempfile
from collections import Counter

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))


def git(store, *args, data=None):
    return subprocess.check_output(['git', '--git-dir=' + str(store), *args], input=data,
                                   env=BASE).strip()


def publish(store, entries):
    # Build the fixture independently of the CLI's private-index publisher.
    root = {}
    for path, oid in entries.items():
        node = root
        parts = path.split('/')
        for part in parts[:-1]:
            node = node.setdefault(part, {})
        node[parts[-1]] = oid

    def tree(node):
        rows = []
        for name, value in sorted(node.items()):
            if isinstance(value, dict):
                rows.append(b'040000 tree ' + tree(value) + b'\t' + name.encode() + b'\n')
            else:
                rows.append(b'100644 blob ' + value + b'\t' + name.encode() + b'\n')
        return git(store, 'mktree', data=b''.join(rows))

    oid = tree(root)
    git(store, 'update-ref', 'refs/locks/state', oid.decode())
    return oid


def exercise(base, mode):
    store = base / 'store.git'
    env = dict(BASE, GIT_LOCKS_STORE=str(store))
    for job in ('a', 'b'):
        result = subprocess.run([CLI, 'claim', '--job', job, '--holder', 'alice',
                                 '--ttl', '300', job + '.md'], env=env, capture_output=True, check=False)
        assert result.returncode == 0, result
    entries = {line.split(b'\t')[1].decode(): line.split()[2]
               for line in git(store, 'ls-tree', '-r', 'refs/locks/state').splitlines()}
    a_oid = entries['jobs/a']
    a_record = git(store, 'cat-file', 'blob', a_oid.decode()) + b'\n'
    expected = []
    if mode in ('malformed', 'utf8', 'no-paths', 'bad-time', 'bad-alias', 'mixed'):
        if mode == 'utf8':
            damaged = a_record.replace(b'holder: alice', b'holder: \xff')
        elif mode == 'no-paths':
            damaged = a_record[:a_record.index(b'paths:\n')] + b'paths:\n'
        elif mode == 'bad-time':
            damaged = a_record.replace(b'expires: ', b'expires: invalid')
        else:
            damaged = b'not a lock record\n'
        bad_oid = git(store, 'hash-object', '-w', '--stdin', data=damaged)
        entries = {key: bad_oid if value == a_oid else value for key, value in entries.items()}
        expected.append(('record-decodes', 'a'))
        if mode == 'bad-alias':
            entries['jobs/alias'] = bad_oid
            expected.append(('record-decodes', 'alias'))
    if mode in ('stray', 'mixed'):
        key = 'paths/' + git(store, 'hash-object', '--stdin', data=b'unlisted.md').decode()
        entries[key] = entries['jobs/b']
        expected.append(('path-ref-stray', 'refs/locks/' + key))
    if mode in ('orphan', 'mixed'):
        if mode == 'orphan':
            orphan_oid = entries.pop('jobs/a')
            key = 'paths/' + git(store, 'hash-object', '--stdin', data=b'a.md').decode()
        else:
            orphan_oid = git(store, 'hash-object', '-w', '--stdin', data=a_record.replace(b'job: a', b'job: gone'))
            key = 'paths/' + git(store, 'hash-object', '--stdin', data=b'orphan.md').decode()
            entries[key] = orphan_oid
        expected.append(('path-ref-orphan', 'refs/locks/' + key))
    if mode == 'valid-alias':
        entries['jobs/alias'] = a_oid
        expected.append(('job-ref-name', 'alias'))
    before = publish(store, entries)
    objects = git(store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)')
    result = subprocess.run([CLI, 'doctor'], env=env, capture_output=True, check=False)
    assert result.returncode == int(bool(expected)) and not result.stderr, result
    rows = [json.loads(line) for line in result.stdout.decode('utf-8', errors='strict').splitlines()]
    for row in rows:
        VALIDATOR.validate(row)
    findings = rows[:-1]
    actual = Counter((row['check'], row['subject']) for row in findings)
    assert actual == Counter(expected), (mode, actual, expected)
    assert rows[-1]['findings'] == len(expected) and rows[-1]['healthy'] == (not expected), rows[-1]
    assert rows[-1]['operational'] == [], 'structural damage is not an operational impediment'
    assert git(store, 'rev-parse', 'refs/locks/state') == before, 'doctor changed the root'
    assert git(store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)') == objects, 'doctor wrote objects'


def sem_meta(name):
    return b'schema: git-locks-sem/1\nsemaphore: ' + name + b'\ncapacity: 1\ncreated: 1\n'


GEN = b'generation 1 1 1\n'
# A bare sem/<entry> beside a sem/<entry>/ directory of the same name: no writer builds one, but a hand-built or
# corrupt root can (#213). Each case: the root's entries; the list refusal's detail ('' for any store-read detail,
# None for a root list accepts); the doctor findings as (check, subject). doctor reads a semaphore's metadata and
# generation only from sem/<name>/meta and sem/<name>/gen, as validate_relations does, and still decodes a bare
# sem/meta as validate_snapshot does.
BARE_SEM_CASES = {
    'bare-meta-beside-gen': ([('sem/meta', sem_meta(b'meta')), ('sem/meta/gen', GEN)],
                             'semaphore meta: missing capacity metadata', [('sem-meta', 'meta')]),
    'bare-gen-beside-meta': ([('sem/gen', GEN), ('sem/gen/meta', sem_meta(b'gen'))],
                             'semaphore gen: missing generation', [('sem-gen', 'gen')]),
    'bare-meta-alone': ([('sem/meta', sem_meta(b'meta'))],
                        'semaphore meta: missing capacity metadata', [('sem-meta', 'meta'), ('sem-gen', 'meta')]),
    'bare-meta-undecodable': ([('sem/meta', b'not a semaphore record\n'), ('sem/meta/meta', sem_meta(b'meta')),
                               ('sem/meta/gen', GEN)], '', [('sem-record', 'meta')]),
    'bare-meta-misnamed': ([('sem/meta', sem_meta(b'other')), ('sem/meta/meta', sem_meta(b'meta')),
                           ('sem/meta/gen', GEN)], '', [('sem-record', 'meta')]),
    'nested-meta-and-gen': ([('sem/meta/meta', sem_meta(b'meta')), ('sem/meta/gen', GEN)], None, []),
}


def names_other(detail):
    return "'other'" in detail


def bare_sem(base, fmt, case):
    rows, refusal, expected = BARE_SEM_CASES[case]
    store = base / 'store.git'
    subprocess.run(['git', 'init', '-q', '--bare', '--object-format=' + fmt, str(store)], env=BASE, check=True)

    def store_git(*args, data=None):
        return subprocess.run(['git', '--git-dir=' + str(store), *args], input=data, env=BASE,
                              capture_output=True, check=True).stdout.strip()

    def tree(entries):
        # git mktree, not an index: an index cannot hold sem/meta as both a blob and a directory.
        leaves, dirs = [], {}
        for name, oid in entries:
            head, slash, tail = name.partition('/')
            if slash:
                dirs.setdefault(head, []).append((tail, oid))
            else:
                leaves.append(b'100644 blob ' + oid + b'\t' + head.encode() + b'\n')
        for head, inner in dirs.items():
            leaves.append(b'040000 tree ' + tree(inner) + b'\t' + head.encode() + b'\n')
        return store_git('mktree', data=b''.join(leaves))

    root = tree([(name, store_git('hash-object', '-w', '--stdin', data=data)) for name, data in rows])
    store_git('update-ref', 'refs/locks/state', root.decode())
    objects = store_git('cat-file', '--batch-all-objects', '--batch-check=%(objectname)')
    env = dict(BASE, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000')

    listed = subprocess.run([CLI, 'list'], cwd=base, env=env, capture_output=True, check=False)
    if refusal is None:
        assert listed.returncode == 0 and not listed.stderr, listed
    else:
        assert listed.returncode == 2 and not listed.stdout, listed
        error = json.loads(listed.stderr)
        VALIDATOR.validate(error)
        assert error['event'] == 'error' and error['reason'] == 'store-read', error
        assert refusal == '' or error['detail'] == refusal, (error, refusal)

    result = subprocess.run([CLI, 'doctor'], cwd=base, env=env, capture_output=True, check=False)
    assert result.returncode == int(bool(expected)) and not result.stderr, result
    lines = [json.loads(line) for line in result.stdout.decode('utf-8', errors='strict').splitlines()]
    for line in lines:
        VALIDATOR.validate(line)
    assert lines[-1]['event'] == 'doctor', lines
    actual = Counter((line['check'], line['subject']) for line in lines[:-1])
    assert actual == Counter(expected), (case, fmt, actual, expected)
    if case == 'bare-meta-misnamed':
        assert names_other(lines[0]['detail']), (fmt, lines[0])
    assert lines[-1]['findings'] == len(expected) and lines[-1]['healthy'] == (not expected), lines[-1]
    # Compare the observed list refusal with the findings Doctor emitted for this fixture.
    assert (listed.returncode == 2) == bool(actual), (case, listed, actual)
    assert store_git('rev-parse', 'refs/locks/state') == root, 'doctor changed the root'
    assert store_git('cat-file', '--batch-all-objects', '--batch-check=%(objectname)') == objects, 'doctor wrote objects'


for detail, expected in [
    ("meta record names semaphore other", True),
    ("meta record names semaphore [other]", True),
    ("another other_2 other-two other.name", False),
    ("unreadable", False),
]:
    assert names_other(detail) == expected, detail

failures = []
modes = ('healthy', 'malformed', 'utf8', 'no-paths', 'bad-time', 'bad-alias',
         'stray', 'orphan', 'mixed', 'valid-alias')
for mode in modes:
    with tempfile.TemporaryDirectory(prefix='locks-doctor-') as tmp:
        try:
            exercise(Path(tmp), mode)
            print('PASS', mode, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append((mode, repr(error)))
            print('FAIL', mode, repr(error), flush=True)
bare_cases = [(fmt, case) for fmt in ('sha1', 'sha256') for case in BARE_SEM_CASES]
for fmt, case in bare_cases:
    with tempfile.TemporaryDirectory(prefix='locks-doctor-') as tmp:
        try:
            bare_sem(Path(tmp), fmt, case)
            print('PASS', fmt, case, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append((fmt + ' ' + case, repr(error)))
            print('FAIL', fmt, case, repr(error), flush=True)
modes = modes + tuple(bare_cases)
print(f'doctor findings: {len(modes) - len(failures)} passed; {len(failures)} failed')
raise SystemExit(bool(failures))
