#!/usr/bin/env python3
"""Offline recovery replays every fixture of docs/decisions/offline-recovery.md (#142).

Each damaged store is built independently of the production binary: the binary builds only the healthy
baseline of test/store-integrity.py, and the damage is written with hash-object, mktree and update-ref.
A repair must preserve the input byte for byte at the backup, leave doctor healthy, keep exactly the
listed reservations, and accept a guarded claim, extend and release. A refusal must name its class and
change no root, object or ref. Time is GIT_LOCKS_NOW; the interruption cases synchronize on the commit
gate's readiness FIFO and on process exit. Nothing here sleeps or bounds a step by elapsed real time.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import queue
import shutil
import signal
import stat
import tempfile
import threading

import jsonschema
from candidate import CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
ENV = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
COMPARE_REFERENCE = CLI != REFERENCE and os.environ.get('LOCKS_RECOVERY_COMPARE_REFERENCE') == '1'
ARTIFACTS = Path('/work/artifacts')
EVIDENCE = Path(tempfile.mkdtemp(prefix='store-recovery-', dir=ARTIFACTS)) if ARTIFACTS.is_dir() else None
LEGACY_030 = 'schema: git-locks/1\njob: {job}\nholder: carol\nclaimed: 10\nexpires: 70\nfamily: 0\npaths:\n{path}\n'
LEGACY_022 = 'schema: git-locks/1\njob: old\nholder: carol\nclaimed: 10\nexpires: 70\npaths:\nlegacy/a.md\n'
LEGACY_SLOT = 'schema: git-locks-slot/1\nsemaphore: gpu\njob: s0\nholder: carol\nclaimed: 10\nexpires: 70\n'


def git(store, *args, data=None):
    return subprocess.check_output(['git', '--git-dir=' + str(store), *args], input=data, text=True, env=ENV).strip()


def locks(env, args, cwd=None, *, executable=CLI):
    result = subprocess.run([executable, *args], env=env, text=True, capture_output=True, cwd=cwd,
                            stdin=subprocess.DEVNULL, check=False)
    for stream in (result.stdout, result.stderr):
        for line in stream.splitlines():
            VALIDATOR.validate(json.loads(line))
    return result


def rows(text):
    return [json.loads(line) for line in text.splitlines()]


def entries(store, root='refs/locks/state'):
    return {line.split('\t')[1]: line.split()[2] for line in git(store, 'ls-tree', '-r', root).splitlines()}


def publish(store, values):
    # Independent mktree construction, never the production private-index builder.
    root = {}
    for path, oid in values.items():
        parts = path.split('/')
        node = root
        for part in parts[:-1]:
            node = node.setdefault(part, {})
        node[parts[-1]] = oid

    def tree(node):
        lines = [f'040000 tree {tree(value)}\t{name}\n' if isinstance(value, dict)
                 else f'100644 blob {value}\t{name}\n' for name, value in sorted(node.items())]
        return git(store, 'mktree', data=''.join(lines))

    oid = tree(root)
    git(store, 'update-ref', 'refs/locks/state', oid)
    return oid


def blob(store, text):
    return git(store, 'hash-object', '-w', '--stdin', data=text)


def path_key(store, path):
    return 'paths/' + git(store, 'hash-object', '--stdin', data=path)


class Fixture:
    """The healthy baseline at clock 100: jobs a and b (child of a), semaphore gpu with slots s1 and s2."""

    def __init__(self, base, fmt, self_mode=False):
        self.base = base
        self.cwd = None
        if self_mode:
            project = base / 'project'
            subprocess.run(['git', 'init', '-q', f'--object-format={fmt}', str(project)], check=True, env=ENV)
            subprocess.run(['git', '-C', str(project), '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q',
                            '--allow-empty', '-m', 'project'], check=True, env=ENV)
            self.store = project / '.git'
            self.cwd = project
            selector = 'self'
        else:
            self.store = base / 'store.git'
            subprocess.run(['git', 'init', '-q', '--bare', f'--object-format={fmt}', str(self.store)], check=True,
                           env=ENV)
            selector = str(self.store)
        self.env = dict(ENV, GIT_LOCKS_STORE=selector, GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100',
                        TMPDIR=str(base))
        for args in (['claim', '--job', 'a', '--holder', 'alice', '--ttl', '60', 'src/a.md'],
                     ['claim', '--job', 'b', '--holder', 'alice', '--parent', 'a', '--ttl', '60', 'src/b.md'],
                     ['sem', 'create', 'gpu', '--capacity', '2'],
                     ['sem', 'acquire', 'gpu', '--job', 's1', '--holder', 'alice', '--ttl', '60'],
                     ['sem', 'acquire', 'gpu', '--job', 's2', '--holder', 'bob', '--ttl', '60']):
            result = self.run(*args)
            assert result.returncode == 0 and not result.stderr, result
        self.values = entries(self.store)
        self.backup = base / 'backup'

    def run(self, *args, clock=None):
        env = self.env if clock is None else dict(self.env, GIT_LOCKS_NOW=str(clock))
        return locks(env, list(args), cwd=self.cwd)

    def recover(self, clock=None):
        return self.run('recover', '--offline', '--backup', str(self.backup), clock=clock)

    def replace(self, key, before, after):
        old = self.values[key]
        record = git(self.store, 'cat-file', 'blob', old)
        assert before in record
        new = blob(self.store, record.replace(before, after) + '\n')
        for path, oid in list(self.values.items()):
            if oid == old:
                self.values[path] = new
        return new

    def damage(self, mode):
        pa = path_key(self.store, 'src/a.md')
        if mode == 'legacy-shadow':
            # An expired legacy record still named by the index entry of a path that live job a lists.
            oid = blob(self.store, LEGACY_030.format(job='old', path='src/a.md'))
            self.values['jobs/old'] = oid
            self.values[pa] = oid
        elif mode in ('nul-record', 'nul-shared-with-token'):
            oid = blob(self.store, LEGACY_030.format(job='old', path='legacy/a.md') + '\0\n')
            self.values['jobs/old'] = oid
            if mode == 'nul-shared-with-token':
                self.values['sem/gpu/gen'] = oid
        elif mode in ('nul-meta', 'nul-generation'):
            entry = 'sem/gpu/meta' if mode == 'nul-meta' else 'sem/gpu/gen'
            self.values[entry] = blob(self.store, git(self.store, 'cat-file', 'blob', self.values[entry]) + '\0\n')
        elif mode in ('legacy-030', 'legacy-022'):
            text = LEGACY_030.format(job='old', path='legacy/a.md') if mode == 'legacy-030' else LEGACY_022
            oid = blob(self.store, text)
            self.values['jobs/old'] = oid
            self.values[path_key(self.store, 'legacy/a.md')] = oid
        elif mode == 'legacy-slot':
            self.values['sem/gpu/slots/s0'] = blob(self.store, LEGACY_SLOT)
        elif mode == 'legacy-parent':
            oid = blob(self.store, LEGACY_030.format(job='a', path='src/a.md'))
            self.values['jobs/a'] = oid
            self.values[pa] = oid
        elif mode == 'missing-path':
            del self.values[pa]
        elif mode == 'wrong-path':
            self.values[pa] = self.values['jobs/b']
        elif mode == 'orphan-path':
            del self.values['jobs/b']
        elif mode == 'stray-path':
            self.values['paths/' + 'f' * len(self.values['jobs/a'])] = self.values['jobs/b']
        elif mode == 'bad-meta':
            self.replace('sem/gpu/meta', 'capacity: 2', 'capacity: x')
        elif mode == 'second-owner':
            record = git(self.store, 'cat-file', 'blob', self.values['jobs/a'])
            self.values['jobs/c'] = blob(self.store, record.replace('job: a', 'job: c') + '\n')
        elif mode == 'missing-parent':
            self.replace('jobs/b', 'parent: a', 'parent: absent')
        elif mode == 'parent-holder':
            self.replace('jobs/b', 'holder: alice', 'holder: bob')
        elif mode == 'family-cycle':
            self.replace('jobs/a', 'holder: alice', 'holder: alice\nparent: b')
        elif mode == 'missing-meta':
            del self.values['sem/gpu/meta']
        elif mode == 'missing-gen':
            del self.values['sem/gpu/gen']
        elif mode == 'over-capacity':
            self.replace('sem/gpu/meta', 'capacity: 2', 'capacity: 1')
        elif mode == 'prefix-overlap':
            oid = self.replace('jobs/a', 'src/a.md', 'src/')
            del self.values[pa]
            self.values[path_key(self.store, 'src/')] = oid
        elif mode == 'unknown-entry':
            self.values['future/authority'] = self.values['jobs/a']
        elif mode == 'duplicate-parent':
            # Two expired malformed records; c names p only in its second parent header.
            parent = blob(self.store, LEGACY_030.format(job='p', path='legacy/p.md'))
            child = blob(self.store, LEGACY_030.format(job='c', path='legacy/c.md').replace(
                'expires: 70\n', 'expires: 70\nparent: zz\nparent: p\n'))
            self.values.update({'jobs/p': parent, path_key(self.store, 'legacy/p.md'): parent,
                                'jobs/c': child, path_key(self.store, 'legacy/c.md'): child})
        elif mode in ('state-lock', 'packed-refs-lock', 'missing-object', 'legacy-beside-root'):
            pass  # written after the root is published
        else:
            raise AssertionError(mode)
        root = publish(self.store, self.values)
        if mode == 'state-lock':
            (self.store / 'refs/locks/state.lock').write_text('left behind\n')
        elif mode == 'packed-refs-lock':
            (self.store / 'packed-refs.lock').write_text('left behind\n')
        elif mode == 'missing-object':
            oid = self.values['jobs/b']
            (self.store / 'objects' / oid[:2] / oid[2:]).unlink()
        elif mode == 'legacy-beside-root':
            git(self.store, 'update-ref', 'refs/locks/jobs/legacy', self.values['jobs/b'])
        return root


def tree_state(top):
    """Every path under top with its type, permission bits and bytes (or link target)."""
    out = {}
    for directory, dirs, files in os.walk(top):
        for name in dirs + files:
            path = Path(directory) / name
            info = path.lstat()
            key = str(path.relative_to(top))
            if stat.S_ISLNK(info.st_mode):
                out[key] = ('link', os.readlink(path))
            elif stat.S_ISDIR(info.st_mode):
                out[key] = ('dir', stat.S_IMODE(info.st_mode))
            else:
                out[key] = ('file', stat.S_IMODE(info.st_mode), path.read_bytes())
    return out


def authority(store):
    """The root, the set of objects and every ref: what a refusal must leave unchanged."""
    return (git(store, 'for-each-ref', '--format=%(refname) %(objectname)'),
            git(store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)'))


def keep_evidence(name, *results):
    if EVIDENCE is None:
        return
    with (EVIDENCE / f'{name}.jsonl').open('w') as stream:
        for result in results:
            stream.write(result.stdout + result.stderr)


failures = []
checks = 0


def case(name):
    def wrap(function):
        global checks
        try:
            function()
            checks += 1
            print('PASS', name, flush=True)
        except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
            failures.append(name)
            print('FAIL', name, repr(error), flush=True)
        return function
    return wrap


def doctor_healthy(fixture, clock):
    """Doctor's own evidence: exit 0 says healthy; exit 1 only for parent-expired findings it counts."""
    result = fixture.run('doctor', clock=clock)
    lines = rows(result.stdout)
    findings = [line['check'] for line in lines if line['event'] == 'finding']
    summary = [line for line in lines if line['event'] == 'doctor']
    assert len(summary) == 1 and summary[0]['findings'] == len(findings), result
    if result.returncode == 0:
        assert summary[0]['healthy'] is True and not findings, result
    else:
        assert result.returncode == 1 and findings and set(findings) == {'parent-expired'}, result
    return result


def guarded_cycle(fixture, clock):
    claim = fixture.run('claim', '--job', 'fresh', '--holder', 'dana', 'fresh/path.md', clock=clock)
    assert claim.returncode == 0, claim
    acquisition = rows(claim.stdout)[0]['acquisition']
    extend = fixture.run('extend', '--job', 'fresh', '--ttl', '120', '--acquisition', acquisition, clock=clock)
    assert extend.returncode == 0, extend
    release = fixture.run('release', '--job', 'fresh', '--acquisition', acquisition, clock=clock)
    assert release.returncode == 0 and rows(release.stdout)[0]['event'] == 'released', release


def reference_repair(fixture, clock):
    """Replay Bash on a copy of the candidate's exact damaged authority."""
    replay = fixture.base / 'reference-repair'
    replay.mkdir()
    if fixture.cwd is None:
        store = replay / 'store.git'
        cwd = None
        selector = str(store)
    else:
        cwd = replay / 'project'
        cwd.mkdir()
        store = cwd / '.git'
        selector = 'self'
    shutil.copytree(fixture.store, store, symlinks=True)
    before = entries(store)
    env = dict(fixture.env, GIT_LOCKS_STORE=selector)
    if clock is not None:
        env['GIT_LOCKS_NOW'] = str(clock)
    result = locks(env, ['recover', '--offline', '--backup', str(replay / 'backup')], cwd, executable=REFERENCE)
    assert result.returncode == 0 and not result.stderr, result
    return before, entries(store), result


def compare_repaired_entries(before, reference, preview):
    """Equal object IDs prove equal stored records; a new opaque generation has no stable bytes."""
    assert set(preview) == set(reference), (set(preview) - set(reference), set(reference) - set(preview))
    for path, reference_oid in reference.items():
        candidate_oid = preview[path]
        if candidate_oid == reference_oid:
            continue
        regenerated = (path.startswith('sem/') and path.endswith('/gen') and path in before
                       and before[path] not in (reference_oid, candidate_oid))
        assert regenerated, (path, reference_oid, candidate_oid)


def repaired(fixture, name, damaged_root, clock, jobs, then=None):
    before = tree_state(fixture.store)
    reference = reference_repair(fixture, clock) if COMPARE_REFERENCE else None
    result = fixture.recover(clock)
    assert result.returncode == 0 and not result.stderr, result
    lines = rows(result.stdout)
    assert [line['status'] for line in lines] == ['pending', 'repaired'], lines
    receipt = lines[-1]
    assert receipt['root'] == damaged_root and receipt['backup'] == str(fixture.backup), receipt
    assert json.loads(Path(receipt['receipt']).read_text()) == receipt, 'receipt file differs from its line'
    assert Path(receipt['receipt']) == Path(str(fixture.backup) + '.receipt.json')
    assert tree_state(fixture.backup) == before, 'the backup is not the input store byte for byte'
    if reference is not None:
        initial_entries, reference_entries, reference_output = reference
        compare_repaired_entries(initial_entries, reference_entries, entries(fixture.store))
        keep_evidence(f'{name}-reference', reference_output)
        print('PARITY', name, flush=True)
    doctor = doctor_healthy(fixture, clock)
    listed = rows(fixture.run('list', clock=clock).stdout)
    assert sorted(line['job'] for line in listed) == sorted(jobs), listed
    if then:
        then(fixture, receipt, listed)
    guarded_cycle(fixture, clock)
    keep_evidence(name, result, doctor)


def refused(fixture, name, mode, clock, classes):
    fixture.damage(mode)
    before = authority(fixture.store)
    result = fixture.recover(clock)
    assert result.returncode == 1 and not result.stdout, result
    lines = rows(result.stderr)
    assert lines and all(line['event'] == 'refused' and line['reason'] == 'recovery' and line['detail']
                         for line in lines), lines
    assert {line['class'] for line in lines} == set(classes), lines
    assert authority(fixture.store) == before, 'a refusal changed the root, the objects or the refs'
    assert not fixture.backup.exists() and not Path(str(fixture.backup) + '.receipt.json').exists()
    keep_evidence(name, result)


REPAIRS = [
    # name, damage mode, clock, surviving jobs
    ('legacy-030-expired', 'legacy-030', 100, ['a', 'b']),
    ('legacy-022-expired', 'legacy-022', 100, ['a', 'b']),
    ('legacy-shadow-expired', 'legacy-shadow', 100, ['a', 'b']),
    ('legacy-slot-expired', 'legacy-slot', 100, ['a', 'b']),
    ('missing-path', 'missing-path', 100, ['a', 'b']),
    ('wrong-path', 'wrong-path', 100, ['a', 'b']),
    ('stray-path', 'stray-path', 100, ['a', 'b']),
    ('orphan-expired', 'orphan-path', 200, ['a']),
    ('state-lock', 'state-lock', 100, ['a', 'b']),
    ('packed-refs-lock', 'packed-refs-lock', 100, ['a', 'b']),
]
REFUSALS = [
    # name, damage mode, clock, classes named
    ('legacy-030-live', 'legacy-030', 50, ['malformed-record']),
    ('nul-record', 'nul-record', 100, ['malformed-record']),
    ('nul-meta', 'nul-meta', 100, ['other']),
    ('nul-generation', 'nul-generation', 100, ['other']),
    ('nul-shared-with-token', 'nul-shared-with-token', 100, ['other']),
    ('legacy-parent', 'legacy-parent', 100, ['malformed-record']),
    ('bad-meta', 'bad-meta', 100, ['other']),
    ('missing-object', 'missing-object', 100, ['missing-object']),
    ('legacy-beside-root', 'legacy-beside-root', 100, ['incomplete-migration']),
    ('orphan-live', 'orphan-path', 100, ['ambiguous-ownership']),
    ('two-owners-prefix', 'prefix-overlap', 100, ['ambiguous-ownership']),
    ('two-owners-path', 'second-owner', 100, ['ambiguous-ownership']),
    ('families-missing-parent', 'missing-parent', 100, ['other']),
    ('families-parent-holder', 'parent-holder', 100, ['other']),
    ('families-cycle', 'family-cycle', 100, ['other']),
    ('semaphores-missing-meta', 'missing-meta', 100, ['other']),
    ('semaphores-missing-gen', 'missing-gen', 100, ['other']),
    ('semaphores-over-capacity', 'over-capacity', 100, ['other']),
    ('unknown-entry', 'unknown-entry', 100, ['other']),
    ('duplicate-parent', 'duplicate-parent', 100, ['malformed-record']),
]


def legacy_gone(fixture, receipt, listed):
    after = entries(fixture.store)
    gone = ('jobs/old', path_key(fixture.store, 'legacy/a.md'))
    assert after == {k: v for k, v in fixture.values.items() if k not in gone}, after
    check = fixture.run('check', 'legacy/a.md')
    assert check.returncode == 0 and rows(check.stdout)[0]['state'] == 'free', check


def slot_gone(fixture, receipt, listed):
    after = entries(fixture.store)
    assert 'sem/gpu/slots/s0' not in after and after['sem/gpu/gen'] != fixture.values['sem/gpu/gen'], after
    for key in ('sem/gpu/meta', 'sem/gpu/slots/s1', 'sem/gpu/slots/s2'):
        assert after[key] == fixture.values[key], key
    show = rows(fixture.run('sem', 'show', 'gpu').stdout)[0]
    assert show['live'] == 2, show


def root_kept(fixture, receipt, listed):
    assert receipt['repaired_root'] == receipt['root'], receipt
    assert not (fixture.store / 'refs/locks/state.lock').exists()
    assert not (fixture.store / 'packed-refs.lock').exists()


def index_check(name):
    if name == 'missing-path' or name == 'wrong-path':
        return lambda f, r, l: _index(f, {path_key(f.store, 'src/a.md'): f.values['jobs/a']})
    if name == 'stray-path':
        return lambda f, r, l: _index(f, {'paths/' + 'f' * len(f.values['jobs/a']): None})
    if name == 'orphan-expired':
        return lambda f, r, l: (_index(f, {path_key(f.store, 'src/b.md'): None}),
                                _assert(l[0]['state'] == 'expired', l))
    if name == 'legacy-shadow-expired':
        return lambda f, r, l: _index(f, {path_key(f.store, 'src/a.md'): f.values['jobs/a'], 'jobs/old': None})
    if name in ('state-lock', 'packed-refs-lock'):
        return root_kept
    return {'legacy-030-expired': legacy_gone, 'legacy-022-expired': legacy_gone,
            'legacy-slot-expired': slot_gone}[name]


def _index(fixture, expected):
    after = entries(fixture.store)
    for key, value in expected.items():
        assert after.get(key) == value, (key, after.get(key), value)


def _assert(condition, detail):
    assert condition, detail


for fmt in ('sha1', 'sha256'):
    for name, mode, clock, jobs in REPAIRS:
        @case(f'{name} ({fmt})')
        def _(fmt=fmt, name=name, mode=mode, clock=clock, jobs=jobs):
            with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
                fixture = Fixture(Path(tmp), fmt)
                repaired(fixture, f'{name}-{fmt}', fixture.damage(mode), clock, jobs, index_check(name))

    @case(f'combined ({fmt})')
    def _(fmt=fmt):
        with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
            fixture = Fixture(Path(tmp), fmt)
            damaged_root = fixture.damage('legacy-030')
            (fixture.store / 'refs/locks/state.lock').write_text('left behind\n')

            def then(f, receipt, listed):
                legacy_gone(f, receipt, listed)
                assert receipt['repaired_root'] != receipt['root'] and not (f.store / 'refs/locks/state.lock').exists()
                assert receipt['classes'] == ['lock-residue', 'malformed-record'], receipt
            repaired(fixture, f'combined-{fmt}', damaged_root, 100, ['a', 'b'], then)

    for name, mode, clock, classes in REFUSALS:
        @case(f'{name} ({fmt}) is refused')
        def _(fmt=fmt, name=name, mode=mode, clock=clock, classes=classes):
            with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
                refused(Fixture(Path(tmp), fmt), f'{name}-{fmt}', mode, clock, classes)

    @case(f'self mode repairs only the lock store ({fmt})')
    def _(fmt=fmt):
        with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
            fixture = Fixture(Path(tmp), fmt, self_mode=True)
            git(fixture.store, 'branch', 'feature')
            git(fixture.store, 'tag', 'v1')
            (fixture.store / 'unknown-file').write_bytes(b'project bytes\x00\n')
            foreign = git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)', 'refs/heads',
                          'refs/tags')
            keep = {name: (fixture.store / name).read_bytes() for name in ('HEAD', 'config', 'unknown-file')}
            repaired(fixture, f'self-mode-{fmt}', fixture.damage('legacy-030'), 100, ['a', 'b'], legacy_gone)
            assert git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)', 'refs/heads',
                       'refs/tags') == foreign
            assert {name: (fixture.store / name).read_bytes() for name in keep} == keep

    @case(f'self-packed-lock is refused ({fmt})')
    def _(fmt=fmt):
        with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
            refused(Fixture(Path(tmp), fmt, self_mode=True), f'self-packed-lock-{fmt}', 'packed-refs-lock', 100,
                    ['lock-residue'])


@case('a store selected through a symbolic link is copied, not linked')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        link = fixture.base / 'link.git'
        link.symlink_to(fixture.store)
        fixture.env['GIT_LOCKS_STORE'] = str(link)
        fixture.damage('state-lock')
        before = tree_state(fixture.store)
        result = fixture.recover()
        assert result.returncode == 0 and [line['status'] for line in rows(result.stdout)] == \
            ['pending', 'repaired'], result
        assert not fixture.backup.is_symlink() and fixture.backup.is_dir(), 'the backup is a link to the store'
        assert tree_state(fixture.backup) == before, 'the backup is not the input store byte for byte'
        assert not (fixture.store / 'refs/locks/state.lock').exists(), 'the lock file was not removed'


@case('a healthy store has nothing to repair')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        before = authority(fixture.store)
        result = fixture.recover()
        assert result.returncode == 0 and not result.stderr, result
        assert [line['status'] for line in rows(result.stdout)] == ['clean'], result
        assert rows(result.stdout)[0]['root'] == git(fixture.store, 'rev-parse', 'refs/locks/state'), result
        assert authority(fixture.store) == before, 'objects were written'
        assert not fixture.backup.exists()


@case('an unreadable legacy store points to offline migration')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        oid = blob(fixture.store, 'unknown legacy directory token\0\n')
        git(fixture.store, 'update-ref', '-d', 'refs/locks/state')
        git(fixture.store, 'update-ref', 'refs/locks/dirs/invalid+legacy', oid)
        before = authority(fixture.store)
        result = fixture.recover()
        assert result.returncode == 2 and not result.stdout, result
        assert rows(result.stderr) == [{
            'event': 'error', 'reason': 'store-read',
            'detail': 'legacy per-ref state: stop all writers, then run git locks migrate --offline',
        }], result
        assert authority(fixture.store) == before
        assert not fixture.backup.exists() and not Path(str(fixture.backup) + '.receipt.json').exists()
        keep_evidence('legacy-unreadable', result)


@case('a dangling symbolic root is refused even beside a legacy ref')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        git(fixture.store, 'update-ref', '-d', 'refs/locks/state')
        git(fixture.store, 'symbolic-ref', 'refs/locks/state', 'refs/locks/absent')
        git(fixture.store, 'update-ref', 'refs/locks/jobs/legacy', fixture.values['jobs/a'])
        before = tree_state(fixture.store)
        result = fixture.recover()
        assert result.returncode == 1 and not result.stdout, result
        assert [line['class'] for line in rows(result.stderr)] == ['other'], result
        assert tree_state(fixture.store) == before and not fixture.backup.exists()
        keep_evidence('legacy-beside-dangling-root', result)


@case('a store whose only finding is parent-expired needs no repair')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        before = tree_state(fixture.store)
        doctor = doctor_healthy(fixture, 200)
        assert doctor.returncode == 1, doctor
        result = fixture.recover(200)
        assert result.returncode == 0 and not result.stderr, result
        assert [line['status'] for line in rows(result.stdout)] == ['clean'], result
        assert rows(result.stdout)[0]['root'] == git(fixture.store, 'rev-parse', 'refs/locks/state'), result
        assert tree_state(fixture.store) == before
        assert not fixture.backup.exists() and not Path(str(fixture.backup) + '.receipt.json').exists()
        keep_evidence('parent-expired-clean', result, doctor)


@case('without --offline nothing is read or written')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        base = Path(tmp)
        trace = base / 'trace'
        env = dict(ENV, GIT_LOCKS_STORE=str(base / 'absent.git'), GIT_LOCKS_TEST_HOOKS='1',
                   GIT_LOCKS_TRACE=str(trace))
        for args in (['recover', '--backup', str(base / 'backup')], ['recover']):
            result = locks(env, args)
            assert result.returncode == 2 and not result.stdout, result
            line = json.loads(result.stderr)
            assert line['reason'] == 'usage' and '--offline' in line['detail'], line
        assert not (base / 'absent.git').exists() and not (base / 'backup').exists() and not trace.exists()


@case('without --offline a damaged store is neither read nor written')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        fixture.damage('legacy-030')
        (fixture.store / 'refs/locks/state.lock').write_text('left behind\n')
        before = (authority(fixture.store), tree_state(fixture.store))
        trace = fixture.base / 'trace'
        env = dict(fixture.env, GIT_LOCKS_TRACE=str(trace))
        for args in (['recover', '--backup', str(fixture.backup)], ['recover', '--backup', str(fixture.backup),
                                                                     '--bogus']):
            result = locks(env, args)
            assert result.returncode == 2 and not result.stdout, result
            line = json.loads(result.stderr)
            assert line['reason'] == 'usage', line
        assert '--offline' in json.loads(locks(env, ['recover', '--backup', str(fixture.backup)]).stderr)['detail']
        assert (authority(fixture.store), tree_state(fixture.store)) == before, 'the store changed'
        assert not trace.exists() and not fixture.backup.exists()
        # The same environment does read the store once --offline is given: the trace is a live oracle.
        assert locks(env, ['recover', '--offline', '--backup', str(fixture.backup)]).returncode == 0
        assert 'snapshot' in trace.read_text()


def gated(fixture, clock, during):
    """Run recover up to its commit gate, call during(process), and return the finished process."""
    gate = fixture.base / 'gate'
    ready = fixture.base / 'gate.ready'
    os.mkfifo(ready)
    env = dict(fixture.env, GIT_LOCKS_NOW=str(clock), GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate))
    process = subprocess.Popen([CLI, 'recover', '--offline', '--backup', str(fixture.backup)], env=env, text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, stdin=subprocess.DEVNULL,
                               start_new_session=True)
    try:
        # Whichever comes first ends the wait: the readiness line or the process exit. No timeout.
        events = queue.Queue()
        threading.Thread(target=lambda: events.put(('ready', ready.read_text())), daemon=True).start()
        threading.Thread(target=lambda: events.put(('exit', process.wait())), daemon=True).start()
        kind, _ = events.get()
        assert kind == 'ready', f'recover exited {process.returncode} before its commit gate'
        during(process, gate)
        stdout, stderr = process.communicate()
    finally:
        if process.poll() is None:  # a failed step never leaves the gated process behind
            os.killpg(process.pid, signal.SIGKILL)
            process.communicate()
    for line in (stdout + stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return process.returncode, stdout, stderr


@case('interruption before publication leaves a pending receipt')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        damaged_root = fixture.damage('legacy-030')
        before = tree_state(fixture.store)
        refs = git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)')
        status, stdout, _ = gated(fixture, 100, lambda process, gate: os.killpg(process.pid, signal.SIGKILL))
        assert status == -signal.SIGKILL, status
        assert [line['status'] for line in rows(stdout)] == ['pending'], stdout
        receipt = json.loads(Path(str(fixture.backup) + '.receipt.json').read_text())
        assert receipt['status'] == 'pending' and receipt['root'] == damaged_root, receipt
        assert git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)') == refs
        assert tree_state(fixture.backup) == before, 'the backup changed'
        assert fixture.run('list').returncode == 2, 'the damaged store must still be refused'


@case('a writer that moves the root makes the repair a refusal')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        fixture.damage('legacy-030')
        moved = {}

        def writer(process, gate):
            values = dict(fixture.values)
            del values['jobs/old']
            moved['root'] = publish(fixture.store, values)
            gate.write_text('')
        status, stdout, stderr = gated(fixture, 100, writer)
        assert status == 1, (status, stdout, stderr)
        assert [line['class'] for line in rows(stderr)] == ['concurrent-writer'], stderr
        assert [line['status'] for line in rows(stdout)] == ['pending', 'refused'], stdout
        assert json.loads(Path(str(fixture.backup) + '.receipt.json').read_text())['status'] == 'refused'
        assert git(fixture.store, 'rev-parse', 'refs/locks/state') == moved['root']


@case('a backup that fails partway leaves the store untouched')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        fixture.damage('legacy-030')
        before = authority(fixture.store)
        shims = fixture.base / 'shims'
        shims.mkdir()
        # A copy that creates its destination, then fails as a full disk would.
        (shims / 'cp').write_text('#!/bin/sh\nfor last; do :; done\nmkdir "$last"\n'
                                  'echo "cp: No space left on device" >&2\nexit 1\n')
        (shims / 'cp').chmod(0o755)
        env = dict(fixture.env, PATH=f'{shims}{os.pathsep}{fixture.env["PATH"]}')
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 1 and not result.stdout, result
        assert [line['class'] for line in rows(result.stderr)] == ['backup'], result
        assert authority(fixture.store) == before
        assert fixture.backup.is_dir(), 'the partial backup is left for inspection'
        assert not Path(str(fixture.backup) + '.receipt.json').exists()


def shimmed(fixture, name, script):
    """fixture's environment with an executable `name` on PATH ahead of the real one."""
    shims = fixture.base / 'shims'
    shims.mkdir(exist_ok=True)
    (shims / name).write_text(script)
    (shims / name).chmod(0o755)
    return dict(fixture.env, PATH=f'{shims}{os.pathsep}{fixture.env["PATH"]}')


for tool, script in (('du', '#!/bin/sh\necho "du: cannot measure"\n'),
                     ('df', '#!/bin/sh\necho "Filesystem 1024-blocks Used Available"\necho "x y z unknown"\n')):
    @case(f'an unreadable free-space check ({tool}) is a refusal')
    def _(tool=tool, script=script):
        with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
            fixture = Fixture(Path(tmp), 'sha1')
            fixture.damage('legacy-030')
            before = (authority(fixture.store), tree_state(fixture.store))
            result = locks(shimmed(fixture, tool, script), ['recover', '--offline', '--backup', str(fixture.backup)])
            assert result.returncode == 1 and not result.stdout, result
            assert [line['class'] for line in rows(result.stderr)] == ['backup'], result
            assert (authority(fixture.store), tree_state(fixture.store)) == before
            assert not fixture.backup.exists() and not Path(str(fixture.backup) + '.receipt.json').exists()


def with_doctor_lines(fixture, text):
    """GIT_LOCKS_DOCTOR_APPEND: lines recover reads after doctor's own findings (test hook)."""
    path = fixture.base / 'doctor-lines'
    path.write_text(text)
    return dict(fixture.env, GIT_LOCKS_DOCTOR_APPEND=str(path))


for label, line in (
        ('a doctor finding line recover cannot parse', '{"event":"finding","check":"unparsed" broken}\n'),
        ('a clean plan that doctor does not confirm',
         '{"event":"finding","check":"path-ref-stray","subject":"paths/x","detail":"not repaired by any plan"}\n')):
    @case(f'{label} is a refusal')
    def _(line=line):
        with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
            fixture = Fixture(Path(tmp), 'sha1')
            before = (authority(fixture.store), tree_state(fixture.store))
            result = locks(with_doctor_lines(fixture, line), ['recover', '--offline', '--backup', str(fixture.backup)])
            assert result.returncode == 1 and not result.stdout, result
            refusals = rows(result.stderr)
            assert [r['class'] for r in refusals] == ['other'] and all(r['detail'] for r in refusals), result
            assert (authority(fixture.store), tree_state(fixture.store)) == before
            assert not fixture.backup.exists()


@case('doctor\'s operational observation of a lock file leaves recovery\'s classification unchanged')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('state-lock')
        doctor = fixture.run('doctor')
        assert doctor.returncode == 0, doctor
        assert [(o['check'], o['subject']) for o in rows(doctor.stdout)[-1]['operational']] == \
            [('lock-file', 'refs/locks/state.lock')], doctor
        result = fixture.recover()
        assert result.returncode == 0 and not result.stderr, result
        receipt = rows(result.stdout)[-1]
        assert receipt['status'] == 'repaired' and receipt['classes'] == ['lock-residue'], receipt
        assert receipt['root'] == receipt['repaired_root'] == root, receipt
        assert rows(doctor_healthy(fixture, None).stdout)[-1]['operational'] == []


@case('a healthy store with an executable hook is clean, and the hook is not run')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        marker = fixture.base / 'hook-ran'
        hook = fixture.store / 'hooks/reference-transaction'
        hook.parent.mkdir(exist_ok=True)
        hook.write_text(f'#!/bin/sh\ntouch "{marker}"\n')
        hook.chmod(0o755)
        before = authority(fixture.store)
        result = fixture.recover()
        assert result.returncode == 0 and not result.stderr, result
        assert [line['status'] for line in rows(result.stdout)] == ['clean'], result
        assert authority(fixture.store) == before and not fixture.backup.exists()
        assert not marker.exists() and hook.is_file(), 'the hook ran or was removed'


@case('the doctor-lines hook needs the test opt-in')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        env = with_doctor_lines(fixture, '')
        env = {k: v for k, v in env.items() if k not in ('GIT_LOCKS_TEST_HOOKS', 'GIT_LOCKS_NOW')}
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 2 and json.loads(result.stderr)['reason'] == 'usage', result


@case('a failed generation-token write leaves a failed receipt')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('legacy-slot')
        # Only the new generation token is written with hash-object -w; fail exactly that write.
        env = shimmed(fixture, 'git', '#!/bin/sh\ncase " $* " in *" hash-object -w "*) '
                      'echo "fatal: unable to write object" >&2; exit 128;; esac\n'
                      f'exec {shutil.which("git")} "$@"\n')
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 2 and json.loads(result.stderr)['reason'] == 'store-write', result
        assert [line['status'] for line in rows(result.stdout)] == ['pending', 'failed'], result
        assert json.loads(Path(str(fixture.backup) + '.receipt.json').read_text())['status'] == 'failed'
        assert git(fixture.store, 'rev-parse', 'refs/locks/state') == root


def after_copy(fixture, then):
    """fixture's environment with a cp that copies, then runs the shell line `then` (another writer)."""
    return shimmed(fixture, 'cp', f'#!/bin/sh\n{shutil.which("cp")} "$@" || exit\n{then}\n')


@case('a backup verification mismatch leaves the original store and creates no receipt')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        fixture.damage('legacy-030')
        before = tree_state(fixture.store)
        env = after_copy(fixture, f"printf 'verification fixture\n' > '{fixture.backup}/different'")
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 1 and not result.stdout, result
        assert rows(result.stderr) == [{
            'event': 'refused', 'reason': 'recovery', 'class': 'backup', 'subject': str(fixture.backup),
            'detail': 'the copy differs from the store and is left for inspection; the store is untouched',
        }], result
        assert tree_state(fixture.store) == before and (fixture.backup / 'different').is_file()
        assert not Path(str(fixture.backup) + '.receipt.json').exists()
        keep_evidence('backup-verification-mismatch', result)


@case('a publication failure writes a failed receipt and leaves the old root')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('legacy-030')
        before = tree_state(fixture.store)
        before_refs = git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)')
        env = shimmed(fixture, 'git', '#!/bin/sh\ncase " $* " in *" update-ref --no-deref --stdin "*)\n'
                      '  echo "fatal: fixture denies publication" >&2; exit 128;;\nesac\n'
                      f'exec {shutil.which("git")} "$@"\n')
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 2, result
        error, = rows(result.stderr)
        assert error['event'] == 'error' and error['reason'] == 'store-write', error
        assert 'could not publish the repaired root' in error['detail'] and 'fixture denies publication' in error['detail'], error
        pending, failed = rows(result.stdout)
        assert (pending['status'], failed['status'], failed['root']) == ('pending', 'failed', root), result
        assert json.loads(Path(failed['receipt']).read_text()) == failed
        assert git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)') == before_refs
        assert tree_state(fixture.backup) == before
        keep_evidence('publication-nonconflict-failure', result)


@case('a lock file replaced at the same path after the backup is a concurrent writer')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('state-lock')
        lock = fixture.store / 'refs/locks/state.lock'
        # Another writer takes the same lock name: new file, new bytes, same path.
        env = after_copy(fixture, f"printf 'another writer\\n' > '{lock}.new' && mv -f '{lock}.new' '{lock}'")
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 1, result
        assert [line['class'] for line in rows(result.stderr)] == ['concurrent-writer'], result
        assert [line['status'] for line in rows(result.stdout)] == ['pending', 'refused'], result
        assert lock.read_text() == 'another writer\n', 'the other writer\'s lock file was removed'
        assert git(fixture.store, 'rev-parse', 'refs/locks/state') == root


@case('a self-mode store selected through a symbolic link keeps packed-refs.lock')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        link = fixture.base / 'alias.git'
        link.symlink_to(fixture.store)
        # Run inside the bare repository and select it under another name: it is the subject's own Git directory.
        fixture.env['GIT_LOCKS_STORE'] = str(link)
        fixture.cwd = fixture.store
        refused(fixture, 'self-alias-packed-lock', 'packed-refs-lock', 100, ['lock-residue'])
        assert (fixture.store / 'packed-refs.lock').read_text() == 'left behind\n'


@case('a root that moves while the store is read is a concurrent writer')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('legacy-030')
        values = dict(fixture.values)
        values['jobs/other'] = values['jobs/a']
        moved = publish(fixture.store, values)
        git(fixture.store, 'update-ref', 'refs/locks/state', root)
        (fixture.store / 'refs/locks/stale.lock').write_text('left behind\n')
        count = fixture.base / 'ls-tree-count'
        # The second tree read is the planning snapshot (the first is the probe): another writer moves the root
        # just after it, so the root recover plans from is older than the one it lists unless it lists first.
        env = shimmed(fixture, 'git', '#!/bin/sh\ncase " $* " in *" ls-tree -r "*)\n'
                      f'  n=$(cat "{count}" 2>/dev/null || echo 0); n=$((n + 1)); echo "$n" > "{count}"\n'
                      f'  if [ "$n" = 2 ]; then {shutil.which("git")} "$@"; rc=$?; '
                      f'{shutil.which("git")} --git-dir="{fixture.store}" update-ref refs/locks/state {moved}; '
                      'exit $rc; fi;;\nesac\n'
                      f'exec {shutil.which("git")} "$@"\n')
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 1, result
        assert [line['class'] for line in rows(result.stderr)] == ['concurrent-writer'], result
        assert [line['status'] for line in rows(result.stdout)] == ['pending', 'refused'], result
        assert (fixture.store / 'refs/locks/stale.lock').exists(), 'a lock file was removed after the root moved'
        assert git(fixture.store, 'rev-parse', 'refs/locks/state') == moved


@case('recovery writes the store it backed up, even if the selecting link moves')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-recovery-') as tmp:
        fixture = Fixture(Path(tmp), 'sha1')
        root = fixture.damage('legacy-030')
        twin = fixture.base / 'twin.git'
        shutil.copytree(fixture.store, twin, symlinks=True)
        link = fixture.base / 'link.git'
        link.symlink_to(fixture.store)
        fixture.env['GIT_LOCKS_STORE'] = str(link)
        # After the copy the selecting link points at an identical twin store.
        env = after_copy(fixture, f"ln -sfn '{twin}' '{link}'")
        result = locks(env, ['recover', '--offline', '--backup', str(fixture.backup)])
        assert result.returncode == 0, result
        assert [line['status'] for line in rows(result.stdout)] == ['pending', 'repaired'], result
        assert git(twin, 'rev-parse', 'refs/locks/state') == root, 'the repair was published to another store'
        assert 'jobs/old' not in entries(fixture.store), 'the backed-up store was not repaired'


print(f'store recovery: {checks} passed; {len(failures)} failed')
assert not failures, f'{len(failures)} recovery checks failed; see above'
