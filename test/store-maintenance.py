#!/usr/bin/env python3
"""Offline maintenance meets the growth bound of docs/decisions/storage-lifecycle.md (#80).

A churn fixture runs a fixed number of claim, extend, release, semaphore and sweep cycles, with expiry and
compare-and-swap candidates that lose a race, in a dedicated SHA-1 and SHA-256 store. `git locks gc --offline`
must then leave no loose object and no garbage, exactly the objects the root reaches, at most 5 + 4S + L + D of
them, a clean fsck and doctor, and a byte-identical `list`. Every refusal (no assertion, self mode, a lock file,
an unsupported store, too little space) must come before any write; a failing or cancelled `git gc` must exit 2
with one error line and leave a store doctor reads. Time is GIT_LOCKS_NOW; races synchronize on the commit
gate's readiness FIFO, a shim's FIFO and process exit. Nothing here sleeps or bounds a step by real time.
"""
import subprocess
from pathlib import Path
from select import POLLIN, poll

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import array
import fcntl
import json
import os
import select
import shutil
import signal
import socket
import stat
import tempfile
import termios

import jsonschema
from candidate import CANDIDATE, CLI, REFERENCE  # bin/git-locks, or LOCKS_TEST_CANDIDATE

arguments = argparse.ArgumentParser()
arguments.add_argument('--rust-gc-wait', action='store_true', help='exercise the Rust preview GC completion gate')
options = arguments.parse_args()

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
ENV = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
REAL_GIT = shutil.which('git')
NOW = 1000
ARTIFACTS = Path('/work/artifacts')
EVIDENCE = Path(tempfile.mkdtemp(prefix='store-maintenance-', dir=ARTIFACTS)) if ARTIFACTS.is_dir() else None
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


def git(store, *args, data=None):
    result = subprocess.run([REAL_GIT, '--git-dir=' + str(store), *args], input=data, text=True, env=ENV,
                            capture_output=True, check=False)
    assert result.returncode == 0, result
    return result.stdout.strip()


def rows(text):
    return [json.loads(line) for line in text.splitlines()]


class Store:
    """A dedicated store of one object format, or (self_mode) a project whose own .git is the store."""

    def __init__(self, base, fmt='sha1', self_mode=False):
        self.base = base
        self.cwd = base  # never the ambient directory: a dedicated store runs from a directory outside any repository
        if self_mode:
            project = base / 'project'
            subprocess.run([REAL_GIT, 'init', '-q', f'--object-format={fmt}', str(project)], check=True, env=ENV)
            self.store = project / '.git'
            self.cwd = project
            selector = 'self'
        else:
            self.store = base / 'store.git'
            subprocess.run([REAL_GIT, 'init', '-q', '--bare', f'--object-format={fmt}', str(self.store)],
                           check=True, env=ENV)
            selector = str(self.store)
        self.env = dict(ENV, GIT_LOCKS_STORE=selector, GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW=str(NOW),
                        TMPDIR=str(base))

    def run(self, *args, clock=None, env=None):
        env = dict(env or self.env)
        if clock is not None:
            env['GIT_LOCKS_NOW'] = str(clock)
        result = subprocess.run([CLI, *args], env=env, text=True, capture_output=True, cwd=self.cwd,
                                stdin=subprocess.DEVNULL, check=False)
        for stream in (result.stdout, result.stderr):
            for line in stream.splitlines():
                VALIDATOR.validate(json.loads(line))
        return result

    def ok(self, *args, clock=None):
        result = self.run(*args, clock=clock)
        assert result.returncode == 0 and not result.stderr, (args, result)
        return result

    def gc(self, env=None):
        return self.run('gc', '--offline', env=env)

    def shimmed(self, name, script):
        """This store's environment with an executable `name` on PATH ahead of the real one."""
        shims = self.base / 'shims'
        shims.mkdir(exist_ok=True)
        (shims / name).write_text(script)
        (shims / name).chmod(0o755)
        return dict(self.env, PATH=f'{shims}{os.pathsep}{self.env["PATH"]}')

    def entries(self, root='refs/locks/state'):
        return {line.split('\t')[1]: line.split()[2] for line in git(self.store, 'ls-tree', '-r', root).splitlines()}

    def count_objects(self):
        return dict(line.split(': ') for line in git(self.store, 'count-objects', '-v').splitlines())

    def reachable(self):
        return git(self.store, 'rev-list', '--objects', 'refs/locks/state').splitlines()


def tree_state(top):
    """Every path under top with its type, permission bits and bytes: what a refusal must leave unchanged."""
    out = {}
    for directory, dirs, files in os.walk(top):
        for name in dirs + files:
            path = Path(directory) / name
            info = path.lstat()
            key = str(path.relative_to(top))
            if stat.S_ISLNK(info.st_mode):
                out[key] = ('symlink', stat.S_IMODE(info.st_mode), os.readlink(path))
            elif stat.S_ISDIR(info.st_mode):
                out[key] = ('dir', stat.S_IMODE(info.st_mode))
            else:
                out[key] = ('file', stat.S_IMODE(info.st_mode), path.read_bytes())
    return out


def one_error(result, reason):
    """Exit 2, nothing on stdout, and exactly one structured error line with this reason."""
    assert result.returncode == 2 and not result.stdout, result
    lines = rows(result.stderr)
    assert len(lines) == 1 and lines[0]['event'] == 'error' and lines[0]['reason'] == reason, result
    return lines[0]


def doctor_reads(fixture):
    result = fixture.run('doctor')
    assert result.returncode == 0 and rows(result.stdout)[-1]['healthy'] is True, result


def until_ready(process, ready):
    """Consume the FIFO notification even if the producer has already exited."""
    with (
        os.fdopen(os.open(ready, os.O_RDWR | os.O_NONBLOCK), 'rb', buffering=0) as fifo,
        os.fdopen(os.pidfd_open(process.pid), 'rb') as exited,
    ):
        readable, _, _ = select.select([fifo, exited], [], [])
        record = fifo.readline() if fifo in readable else b''
        assert record.endswith(b'\n'), f'exited before {ready.name}'
        return record.decode()


@case('a completed fixture can leave a readiness notification or exit without one')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-ready-') as tmp:
        ready = Path(tmp) / 'ready'
        os.mkfifo(ready)
        # Keep queued bytes available until observation. Leave the child waitable
        # so the observer sees the exit descriptor ready in both schedules.
        with os.fdopen(os.open(ready, os.O_RDONLY | os.O_NONBLOCK), 'rb') as keeper:
            for notify in (True, False):
                script = 'printf "ready\\n" > "$1"' if notify else 'exit 0'
                with subprocess.Popen(['sh', '-c', script, 'fixture', str(ready)]) as process:
                    os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOWAIT)
                    if notify:
                        assert until_ready(process, ready) == 'ready\n'
                    else:
                        try:
                            until_ready(process, ready)
                        except AssertionError as error:
                            assert 'exited before ready' in str(error)
                        else:
                            raise AssertionError('accepted an exit without readiness')
            assert keeper.read(1) == b''


def start(fixture, args, env):
    return subprocess.Popen([CLI, *args], env=env, text=True, cwd=fixture.cwd, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)


def stop(process):
    """A step failed while the process may wait at a gate or FIFO: kill its group before collecting it."""
    if process.poll() is None:
        os.killpg(process.pid, signal.SIGKILL)
    process.communicate()


def finish(process):
    try:
        stdout, stderr = process.communicate()
    except BaseException:
        stop(process)
        raise
    for line in (stdout + stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return subprocess.CompletedProcess(process.args, process.returncode, stdout, stderr)


def lost_race(fixture, n):
    """Claim c<n> loses its first compare-and-swap to claim d<n>, replans and wins; both are then released."""
    work = fixture.base / f'race-{n}'
    work.mkdir()
    gate, ready = work / 'gate', work / 'gate.ready'
    os.mkfifo(ready)
    process = start(fixture, ['claim', '--job', f'c{n}', '--holder', 'carol', 'race/c.md'],
                    dict(fixture.env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate)))
    try:
        until_ready(process, ready)
        fixture.ok('claim', '--job', f'd{n}', '--holder', 'dave', 'race/d.md')
        gate.write_text('')
        until_ready(process, ready)  # the second pass: its first candidate lost, it replanned
    except BaseException:
        stop(process)
        raise
    result = finish(process)
    assert result.returncode == 0, result
    fixture.ok('release', '--job', f'c{n}', '--job', f'd{n}')


def churn(fixture, cycles, expiry=True, races=True):
    """The fixed workload: S=1 semaphore; at the end one held lock (keep) and one held slot (s9)."""
    fixture.ok('sem', 'create', 'pool', '--capacity', '2')
    for n in range(cycles):
        fixture.ok('claim', '--job', 'a', '--holder', 'alice', '--ttl', '100', 'src/a/x.md')
        fixture.ok('claim', '--job', 'b', '--holder', 'bob', '--ttl', '100', 'docs/')
        fixture.ok('sem', 'acquire', 'pool', '--job', 's1', '--holder', 'alice', '--ttl', '100')
        fixture.ok('extend', '--job', 'a', '--ttl', '200')
        fixture.ok('release', '--job', 'a')
        fixture.ok('release', '--job', 'b')
        fixture.ok('sem', 'release', 'pool', '--job', 's1')
        if expiry:  # a lease that runs out and is swept at a later clock
            fixture.ok('claim', '--job', 'e', '--holder', 'erin', '--ttl', '10', 'tmp/e.md')
            fixture.ok('sweep', clock=NOW + 20)
        fixture.ok('sweep')
        if races:
            lost_race(fixture, n)
    fixture.ok('claim', '--job', 'keep', '--holder', 'kim', '--ttl', '100000', 'lib/k.md')
    fixture.ok('sem', 'acquire', 'pool', '--job', 's9', '--holder', 'kim', '--ttl', '100000')


def bound(fixture):
    """S, L and D of the current root, and the bound 5 + 4S + L + D."""
    entries = fixture.entries()
    s = len([p for p in entries if p.startswith('sem/') and p.endswith('/meta')])
    records = {oid for p, oid in entries.items() if p.startswith('jobs/') or '/slots/' in p}
    d = len([p for p in entries if p.startswith('dirs/')])
    return s, len(records), d, 5 + 4 * s + len(records) + d


def maintained(fixture, label):
    """Run gc on a stopped store and check every growth condition; return the maintained line."""
    listed = fixture.ok('list').stdout
    entries = fixture.entries()
    measured = rows(fixture.ok('store', '--objects').stdout)[0]['objects']
    result = fixture.gc()
    assert result.returncode == 0 and not result.stderr, result
    line = rows(result.stdout)[0]
    assert line['event'] == 'maintained' and line['before'] == measured, (line, measured)
    counts = fixture.count_objects()
    reachable = fixture.reachable()
    s, l, d, limit = bound(fixture)
    print(f'  {label}: before {measured}; after {line["after"]}; retired {line["retired"]}; '
          f'in-pack {counts["in-pack"]}, reachable {len(reachable)}, S={s} L={l} D={d}, bound {limit}', flush=True)
    if EVIDENCE is not None:
        with (EVIDENCE / 'bound.jsonl').open('a') as stream:
            stream.write(json.dumps({'case': label, 'line': line, 'count_objects': counts, 'S': s, 'L': l, 'D': d,
                                     'bound': limit}) + '\n')
    assert counts['count'] == '0' and counts['garbage'] == '0', counts
    assert int(counts['in-pack']) == len(reachable) <= limit, (counts, len(reachable), limit)
    assert line['after'] == {'loose': 0, 'packed': len(reachable), 'unreachable': 0,
                             'kib': line['after']['kib']}, line
    assert line['root'] == git(fixture.store, 'rev-parse', 'refs/locks/state')
    after = fixture.entries()
    kept = {p: oid for p, oid in entries.items() if not p.startswith('dirs/')}
    assert {p: oid for p, oid in after.items() if not p.startswith('dirs/')} == kept, 'an authority entry changed'
    assert len([p for p in entries if p.startswith('dirs/')]) - line['retired'] == d
    named = {oid for p, oid in after.items() if not p.startswith('dirs/')}
    assert all(oid in named for p, oid in after.items() if p.startswith('dirs/')), 'a dirs/ entry alone keeps a record'
    git(fixture.store, 'fsck', '--connectivity-only', '--no-dangling')
    for oid in reachable:
        git(fixture.store, 'cat-file', '-e', oid.split()[0])
    doctor_reads(fixture)
    assert fixture.ok('list').stdout == listed, 'list changed'
    return line


for fmt in ('sha1', 'sha256'):
    @case(f'the churn fixture meets the growth bound in a {fmt} store')
    def _(fmt=fmt):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp), fmt)
            churn(fixture, 3)
            assert len(git(fixture.store, 'rev-parse', 'refs/locks/state')) == (40 if fmt == 'sha1' else 64)
            assert rows(fixture.ok('store', '--objects').stdout)[0]['objects']['unreachable'] > 0
            line = maintained(fixture, f'churn {fmt}')
            assert line['retired'] > 0, line
            # The store stays usable: packed refs, a new claim and its release.
            fixture.ok('claim', '--job', 'next', '--holder', 'nia', 'src/a/x.md')
            fixture.ok('release', '--job', 'next')
            doctor_reads(fixture)


@case('the count after maintenance does not depend on the number of cycles')
def _():
    counts = []
    for cycles in (2, 5):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            churn(fixture, cycles, expiry=False, races=False)
            counts.append(maintained(fixture, f'{cycles} sequential cycles')['after']['packed'])
    assert counts[0] == counts[1], counts


@case('an already compact store is maintained again without change')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1)
        first = maintained(fixture, 'first run')
        second = maintained(fixture, 'second run')
        assert second['retired'] == 0 and second['root'] == first['root'], (first, second)
        assert second['before'] == second['after'] == first['after'], (first, second)


@case('a root with nothing to retire is kept, with every object it reaches')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'a', '--holder', 'alice', 'src/deep/a.md')
        root = git(fixture.store, 'rev-parse', 'refs/locks/state')
        reached = fixture.reachable()
        line = maintained(fixture, 'live directory tokens')
        assert line['retired'] == 0 and line['root'] == root, line
        assert fixture.reachable() == reached


@case('an empty store is maintained')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        git(fixture.store, 'hash-object', '-w', '--stdin', data='garbage\n')
        result = fixture.gc()
        assert result.returncode == 0, result
        line = rows(result.stdout)[0]
        assert line['root'] is None and line['retired'] == 0, line
        assert line['before']['unreachable'] == 1 and line['after'] == {'loose': 0, 'packed': 0, 'unreachable': 0,
                                                                        'kib': 0}, line


for retention in ('reflog', 'kept pack', 'store-local retention'):
    @case(f'gc reports a broken growth bound with {retention}')
    def _(retention=retention):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            if retention != 'kept pack':
                git(fixture.store, 'config', 'core.logAllRefUpdates', 'always')
            if retention == 'store-local retention':
                git(fixture.store, 'config', 'gc.reflogExpire', 'never')
                git(fixture.store, 'config', 'gc.reflogExpireUnreachable', 'never')
                fixture.env = fixture.shimmed('git', '#!/bin/sh\nexport GIT_COMMITTER_DATE=2001-01-01T00:00:00Z\n'
                                              f'exec "{REAL_GIT}" "$@"\n')
            fixture.ok('claim', '--job', 'old', '--holder', 'alice', 'a.md')
            old_root = git(fixture.store, 'rev-parse', 'refs/locks/state')
            if retention == 'kept pack':
                git(fixture.store, 'repack', '-ad')
                pack, = (fixture.store / 'objects/pack').glob('*.pack')
                pack.with_suffix('.keep').touch()
            fixture.ok('release', '--job', 'old')
            detail = one_error(fixture.gc(), 'store-write')['detail']
            assert 'growth bound' in detail, detail
            assert git(fixture.store, 'cat-file', '-t', old_root) == 'tree'
            doctor_reads(fixture)


for residue in ('duplicate live pack', 'empty garbage file'):
    @case(f'gc refuses a compact live store with a remaining {residue}')
    def _(residue=residue):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            fixture.ok('claim', '--job', 'live', '--holder', 'alice', 'a.md')
            root = maintained(fixture, 'compact live store')['root']
            pack_dir = fixture.store / 'objects/pack'
            if residue == 'duplicate live pack':
                original, = pack_dir.glob('*.pack')
                original.with_suffix('.keep').touch()
                suffix = git(fixture.store, 'pack-objects', str(pack_dir / 'pack'), data=root + '\n')
                assert original.stem != 'pack-' + suffix
                (pack_dir / f'pack-{suffix}.keep').touch()
            else:
                (pack_dir / 'unused-file').touch()
            result = fixture.gc()
            counts = fixture.count_objects()
            reachable = len(fixture.reachable())
            assert int(counts['in-pack']) == reachable + int(residue == 'duplicate live pack'), counts
            assert int(counts['garbage']) == int(residue == 'empty garbage file'), counts
            assert counts['size-garbage'] == counts['count'] == '0', counts
            assert 'growth bound' in one_error(result, 'store-write')['detail']


@case('gc refuses remaining loose objects even when all are reachable')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'live', '--holder', 'alice', 'a.md')
        root = git(fixture.store, 'rev-parse', 'refs/locks/state')
        git(fixture.store, 'prune', '--expire=now')
        before = rows(fixture.ok('store', '--objects').stdout)[0]['objects']
        assert before['loose'] > 0 and before['unreachable'] == 0, before
        env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in *" gc "*) exit 0;; esac\n'
                              f'exec "{REAL_GIT}" "$@"\n')
        detail = one_error(fixture.gc(env=env), 'store-write')['detail']
        assert 'growth bound' in detail and git(fixture.store, 'rev-parse', 'refs/locks/state') == root


@case('without the offline assertion nothing is read or written')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1)
        before = tree_state(fixture.store)
        for args in (['gc'], ['gc', '--online'], ['gc', '--offline', '--now']):
            one_error(fixture.run(*args), 'usage')
        assert tree_state(fixture.store) == before
        missing = fixture.base / 'missing.git'
        env = dict(fixture.env, GIT_LOCKS_STORE=str(missing))
        one_error(fixture.run('gc', env=env), 'usage')
        result = fixture.gc(env=env)
        assert result.returncode == 1 and rows(result.stderr) == [{'event': 'store-missing', 'store': str(missing)}]
        assert not missing.exists(), 'gc created a store'


if Path(CLI).resolve() == ROOT / 'bin/git-locks':
    @case('a failed loose-object scan emits one structured error before mutation')
    def _():
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            real_find = shutil.which('find')
            env = fixture.shimmed('find', '#!/bin/sh\ncase " $* " in *" -type l "*) '
                                  f'echo "unreadable buckets" >&2; exit 1;; esac\nexec "{real_find}" "$@"\n')
            before = tree_state(fixture.store)
            assert 'inspect' in one_error(fixture.gc(env=env), 'store-read')['detail']
            assert tree_state(fixture.store) == before


for layout in ('symlink', 'linked pack', 'linked info', 'linked loose directory', 'mixed-case loose directory', 'alternates', 'alternates loop', 'dangling alternates'):
    @case(f'gc refuses a non-dedicated object directory: {layout}')
    def _(layout=layout):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            objects = fixture.store / 'objects'
            external = fixture.base / 'external'
            if layout == 'symlink':
                objects.rename(external)
                objects.symlink_to(external, target_is_directory=True)
            elif layout in ('linked pack', 'linked info'):
                component = objects / ('pack' if layout == 'linked pack' else 'info')
                component.rename(external)
                (external / 'fixture-marker').write_text('owned by the fixture\n')
                component.symlink_to(external, target_is_directory=True)
            elif layout in ('linked loose directory', 'mixed-case loose directory'):
                external.mkdir()
                (external / 'fixture-marker').write_text('owned by the fixture\n')
                names = (f'{a}{b}' for a in 'abcdef' for b in 'abcdef')
                name = next(name for name in names if not (objects / name).exists())
                spelling = name.capitalize() if layout == 'mixed-case loose directory' else name
                unused = objects / spelling
                unused.symlink_to(external, target_is_directory=True)
            elif layout == 'alternates':
                external.mkdir()
                (objects / 'info' / 'alternates').write_text(str(external) + '\n')
            else:
                target = 'alternates' if layout == 'alternates loop' else 'absent'
                (objects / 'info' / 'alternates').symlink_to(target)
            called = fixture.base / 'gc-called'
            env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in *" gc "*) '
                                  f'touch "{called}"; exit 0;; esac\nexec "{REAL_GIT}" "$@"\n')
            before = tree_state(fixture.store)
            external_before = tree_state(external)
            result = fixture.gc(env=env)
            assert tree_state(fixture.store) == before
            assert tree_state(external) == external_before
            assert not called.exists(), 'Git GC ran on a non-dedicated object directory'
            if layout in ('alternates loop', 'dangling alternates'):
                assert 'inspect' in one_error(result, 'store-read')['detail']
            else:
                assert 'dedicated object directory' in one_error(result, 'usage')['detail']


@case('gc refuses a different resolved store layout before reaching Git GC')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        other_base = Path(tmp) / 'other'
        other_base.mkdir()
        other = Store(other_base)
        # Isolate the path comparison: only the read-only discovery command
        # consults the second empty store. Neither fixture shares storage.
        gc_called = fixture.base / 'gc-called'
        env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in\n'
                              f'  *" --git-common-dir --git-path objects "*) exec "{REAL_GIT}" '
                              f'--git-dir="{other.store}" rev-parse --path-format=absolute '
                              '--git-common-dir --git-path objects;;\n'
                              f'  *" gc "*) touch "{gc_called}"; exit 1;;\nesac\nexec "{REAL_GIT}" "$@"\n')
        before = [tree_state(store) for store in (fixture.store, other.store)]
        refused = one_error(fixture.gc(env=env), 'usage')
        assert 'dedicated object directory' in refused['detail'], refused
        assert not gc_called.exists()
        assert [tree_state(store) for store in (fixture.store, other.store)] == before
        env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in\n'
                              '  *" --git-common-dir --git-path objects "*) echo unavailable >&2; exit 1;;\n'
                              f'  *" gc "*) touch "{gc_called}"; exit 1;;\nesac\nexec "{REAL_GIT}" "$@"\n')
        refused = one_error(fixture.gc(env=env), 'store-read')
        assert 'cannot resolve the GC object directory' in refused['detail'], refused
        assert not gc_called.exists()
        assert [tree_state(store) for store in (fixture.store, other.store)] == before


@case('gc accepts an empty alternates file in a dedicated store')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        (fixture.store / 'objects' / 'info' / 'alternates').touch()
        assert rows(fixture.ok('gc', '--offline').stdout)[0]['event'] == 'maintained'


@case('self mode is refused, and the project keeps its refs and dangling objects')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp), self_mode=True)
        project = ['-C', str(fixture.cwd), '-c', 'user.name=t', '-c', 'user.email=t@t']
        subprocess.run([REAL_GIT, *project, 'commit', '-q', '--allow-empty', '-m', 'project'], check=True, env=ENV)
        subprocess.run([REAL_GIT, *project, 'tag', 'v1'], check=True, env=ENV)
        tree = git(fixture.store, 'write-tree')
        dangling = git(fixture.store, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit-tree', tree, '-m', 'dangling')
        churn(fixture, 1, races=False)
        refs = git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)')
        before = git(fixture.store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)')
        one_error(fixture.gc(), 'usage')
        # The same directory selected by its absolute path is refused too.
        env = dict(fixture.env, GIT_LOCKS_STORE=str(fixture.store))
        one_error(fixture.gc(env=env), 'usage')
        assert git(fixture.store, 'for-each-ref', '--format=%(refname) %(objectname)') == refs
        assert git(fixture.store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)') == before
        assert git(fixture.store, 'cat-file', '-t', dangling) == 'commit'


@case('a project repository selected from outside it is refused, keeping its refs and dangling objects')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        # A bare project used as the store from an unrelated directory: no self-mode name points at it.
        fixture = Store(Path(tmp))
        author = ['-c', 'user.name=t', '-c', 'user.email=t@t']
        tree = git(fixture.store, 'write-tree')
        kept = git(fixture.store, *author, 'commit-tree', tree, '-m', 'project')
        git(fixture.store, 'update-ref', 'refs/heads/main', kept)
        dangling = git(fixture.store, *author, 'commit-tree', tree, '-m', 'dangling')
        churn(fixture, 1, races=False)
        before = tree_state(fixture.store)
        assert 'refs/heads/main' in one_error(fixture.gc(), 'usage')['detail']
        assert tree_state(fixture.store) == before
        assert git(fixture.store, 'cat-file', '-t', dangling) == 'commit'


@case('store --objects on a store missing a reachable object prints one store-read line')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'a', '--holder', 'alice', 'a.md')
        record = fixture.entries()['jobs/a']
        (fixture.store / 'objects' / record[:2] / record[2:]).unlink()
        assert 'git rev-list' in one_error(fixture.run('store', '--objects'), 'store-read')['detail']


# The Bash implementation delegates temporary file creation to mktemp.
if not CANDIDATE:
    @case('scratch file failures emit a single JSON diagnostic')
    def scratch_file_failures():
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            fixture = Store(base)
            fixture.ok('claim', '--job', 'kept', '--holder', 'alice', 'kept.md')
            env = fixture.shimmed('mktemp', """#!/bin/sh
case "$*" in
    *"/git-locks-$FAIL_SCRATCH."*) echo 'cannot create scratch file' >&2; exit 1 ;;
esac
exec /usr/bin/mktemp "$@"
""")
            for scratch, command, reason in (
                ('count', ['store', '--objects'], 'store-read'),
                ('gc', ['gc', '--offline'], 'store-write'),
                ('recover', ['recover', '--offline', '--backup', str(base / 'backup')], 'store-read'),
            ):
                result = fixture.run(*command, env=dict(env, FAIL_SCRATCH=scratch))
                assert 'cannot create a temporary file' in one_error(result, reason)['detail']

            # A stale lock makes recovery require a verified backup before repair.
            (fixture.store / 'packed-refs.lock').touch()
            backup = base / 'backup'
            result = fixture.run('recover', '--offline', '--backup', str(backup),
                                 env=dict(env, FAIL_SCRATCH='manifest'))
            assert result.returncode == 1 and not result.stdout, result
            [refusal] = rows(result.stderr)
            assert (refusal['event'], refusal['reason'], refusal['class']) == ('refused', 'recovery', 'backup')
            assert not backup.exists() and (fixture.store / 'packed-refs.lock').exists()


@case('retiring the last directory token publishes the empty tree')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'job', '--holder', 'alice', 'dir/file')
        fixture.ok('release', '--job', 'job')
        tokens = fixture.entries()
        assert tokens and all(path.startswith('dirs/') for path in tokens), tokens
        old_root = git(fixture.store, 'rev-parse', 'refs/locks/state')
        empty = git(fixture.store, 'hash-object', '-t', 'tree', '--stdin', data='')
        assert old_root != empty
        line = maintained(fixture, 'retire last directory token')
        assert line['retired'] == len(tokens) and line['root'] == empty, line
        assert fixture.entries() == {} and line['after']['packed'] == 1, line


@case('maintenance preserves a readable family whose parent has expired')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'parent', '--holder', 'alice', '--ttl', '30', 'a.md')
        fixture.ok('claim', '--job', 'child', '--holder', 'alice', '--parent', 'parent', '--ttl', '30', 'b.md')
        fixture.env['GIT_LOCKS_NOW'] = str(NOW + 31)
        listed = fixture.ok('list').stdout
        root = git(fixture.store, 'rev-parse', 'refs/locks/state')
        before = fixture.run('doctor')
        assert before.returncode == 1 and not before.stderr, before
        findings = [(row['check'], row['subject']) for row in rows(before.stdout) if row['event'] == 'finding']
        assert findings == [('parent-expired', 'child')], findings
        line, = rows(fixture.ok('gc', '--offline').stdout)
        assert line['event'] == 'maintained' and line['root'] == root, line
        assert fixture.ok('list').stdout == listed
        after = fixture.run('doctor')
        assert after.returncode == 1 and after.stdout == before.stdout and not after.stderr, after


@case('store --objects in self mode counts project refs and dangling objects without writing')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp), self_mode=True)
        live = git(fixture.store, 'hash-object', '-w', '--stdin', data='project content')
        git(fixture.store, 'update-ref', 'refs/tags/project-content', live)
        git(fixture.store, 'hash-object', '-w', '--stdin', data='dangling content')
        before = tree_state(fixture.store)
        line, = rows(fixture.ok('store', '--objects').stdout)
        assert line['self'] is True and Path(line['store']).resolve() == fixture.store.resolve(), line
        counts = line['objects']
        assert (counts['loose'], counts['packed'], counts['unreachable']) == (2, 0, 1), counts
        assert tree_state(fixture.store) == before


for utility, output in [('du', 'invalid-size objects'), ('df', 'disk 100 1 invalid-size 1% /')]:
    @case(f'malformed {utility} output refuses maintenance before any write')
    def _(utility=utility, output=output):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            fixture.ok('claim', '--job', 'job', '--holder', 'alice', 'dir/file')
            fixture.ok('release', '--job', 'job')
            before = tree_state(fixture.store)
            env = fixture.shimmed(utility, f"#!/bin/sh\nprintf '%s\\n' '{output}'\n")
            detail = one_error(fixture.gc(env=env), 'store-write')['detail']
            assert f"{utility}: 'invalid-size'" in detail, detail
            assert tree_state(fixture.store) == before


@case('a stale lock file is refused before any write')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        (fixture.store / 'refs/locks/state.lock').write_text('left by a killed writer\n')
        before = tree_state(fixture.store)
        assert 'state.lock' in one_error(fixture.gc(), 'store-write')['detail']
        assert tree_state(fixture.store) == before
        doctor_reads(fixture)


@case('an unsupported store format is refused as store-read before any write')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        # A layout a later version could write: an entry this client does not know.
        index = {'GIT_INDEX_FILE': str(fixture.base / 'edit.index')}
        blob = git(fixture.store, 'hash-object', '-w', '--stdin', data='git-locks-state/2\n')
        for args in (['read-tree', 'refs/locks/state'], ['update-index', '--add', '--cacheinfo', f'100644,{blob},format']):
            subprocess.run([REAL_GIT, '--git-dir=' + str(fixture.store), *args], check=True, env=dict(ENV, **index))
        tree = subprocess.check_output([REAL_GIT, '--git-dir=' + str(fixture.store), 'write-tree'], text=True,
                                       env=dict(ENV, **index)).strip()
        git(fixture.store, 'update-ref', 'refs/locks/state', tree)
        doctor = fixture.run('doctor')
        before = tree_state(fixture.store)
        one_error(fixture.gc(), 'store-read')
        assert tree_state(fixture.store) == before
        again = fixture.run('doctor')
        assert (again.returncode, again.stdout, again.stderr) == (doctor.returncode, doctor.stdout, doctor.stderr)


@case('too little free space is refused before any write')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        before = tree_state(fixture.store)
        env = fixture.shimmed('df', '#!/bin/sh\necho "Filesystem 1024-blocks Used Available Capacity Mounted"\n'
                              'echo "full 100 100 0 100% /"\n')
        assert 'free' in one_error(fixture.gc(env=env), 'store-write')['detail']
        assert tree_state(fixture.store) == before


@case('a failing git gc exits 2 and leaves a healthy store')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        listed = fixture.ok('list').stdout
        env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in *" gc "*) echo "fatal: gc failed" >&2; exit 128;; esac\n'
                              f'exec {REAL_GIT} "$@"\n')
        assert one_error(fixture.gc(env=env), 'store-write')['detail'] == (
            'git gc exited 128; the store keeps its published root: fatal: gc failed')
        doctor_reads(fixture)
        assert fixture.ok('list').stdout == listed


@case('a long git gc diagnostic stays bounded and valid UTF-8')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'j', '--holder', 'h', 'x')
        diagnostic = fixture.base / 'diagnostic'
        env = fixture.shimmed('git', '#!/bin/sh\ncase " $* " in *" gc "*) cat "$GC_DIAGNOSTIC" >&2; '
                              f'exit 79;; esac\nexec {REAL_GIT} "$@"\n')
        env['GC_DIAGNOSTIC'] = str(diagnostic)
        prefix = 'fatal: "pack"\n' + 'x' * (1023 - len('fatal: "pack"\n'))
        for payload, expected in (
                (prefix.encode() + b'!', prefix + '!'),
                (b'fatal\x00ignored', 'fatal'),
                (b'fatal\x00' + b'x' * 4096, 'fatal [truncated]'),
                (prefix.encode() + '€'.encode() + b'x' * 4096, prefix + '� [truncated]')):
            diagnostic.write_bytes(payload)
            detail = one_error(fixture.gc(env=env), 'store-write')['detail']
            assert detail == 'git gc exited 79; the store keeps its published root: ' + expected


@case('SIGTERM during git gc exits 2 and leaves a healthy store')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        listed = fixture.ok('list').stdout
        ready, release = fixture.base / 'gc.ready', fixture.base / 'gc.release'
        os.mkfifo(ready)
        os.mkfifo(release)
        # git gc announces itself, then waits for a release that never comes: SIGTERM must end it.
        env = fixture.shimmed('git', f'#!/bin/sh\ncase " $* " in *" gc "*) echo gc > "{ready}"; read x < "{release}";; '
                              f'esac\nexec {REAL_GIT} "$@"\n')
        process = start(fixture, ['gc', '--offline'], env)
        try:
            until_ready(process, ready)
            os.kill(process.pid, signal.SIGTERM)
        except BaseException:
            stop(process)
            raise
        result = finish(process)
        assert 'cancelled' in one_error(result, 'store-write')['detail']
        doctor_reads(fixture)
        assert fixture.ok('list').stdout == listed


def cancel_gc_tree(reject_group_lookup=False, number=signal.SIGTERM):
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready = fixture.base / 'gc.ready'
        status = fixture.base / 'gc.status'
        os.mkfifo(ready)
        # The Git stand-in records whether its child received TERM directly.
        # USR1 lets the child report a missing TERM and exit even on the old CLI.
        shim = f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signals = {{signal.SIGTERM, signal.SIGUSR1}}
signal.pthread_sigmask(signal.SIG_BLOCK, signals)
child = os.fork()
if child == 0:
    Path({str(ready)!r}).write_text('ready\\n')
    received = signal.sigwait(signals)
    delivered = received == signal.SIGTERM or signal.SIGTERM in signal.sigpending()
    os._exit(0 if delivered else 1)
signal.sigwait({{signal.SIGTERM}})
os.kill(child, signal.SIGUSR1)
_, outcome = os.waitpid(child, 0)
Path({str(status)!r}).write_text(f'{{os.getpid()}} {{child}} {{os.waitstatus_to_exitcode(outcome)}}')
"""
        if reject_group_lookup:
            fixture.shimmed('pgrep', '#!/bin/sh\necho "unsupported group selection" >&2\nexit 1\n')
        process = start(fixture, ['gc', '--offline'], fixture.shimmed('git', shim))
        try:
            until_ready(process, ready)
            scratch, = fixture.base.glob('git-locks-gc.*')
            os.killpg(process.pid, number)  # Git has a group of its own, so only the CLI can pass this on
            result = finish(process)
        finally:
            if process.poll() is None:
                process.terminate()
                process.communicate()
        assert 'cancelled' in one_error(result, 'store-write')['detail']
        leader, child, child_status = map(int, status.read_text().split())
        assert (child_status, scratch.exists()) == (0, False), (child_status, scratch)
        assert all(not Path('/proc', str(pid)).exists() for pid in (leader, child))
        doctor_reads(fixture)


case('cancelling GC signals and reaps Git and its child and removes its scratch file')(cancel_gc_tree)
case('cancelling GC confirms group membership when pgrep rejects its group option')(
    lambda: cancel_gc_tree(reject_group_lookup=True))
if CLI == REFERENCE:
    case('a terminal hangup cancels GC instead of leaving Git to prune alone')(
        lambda: cancel_gc_tree(number=signal.SIGHUP))


def await_gc_exit(handle, name):
    # The suite watchdog contains hangs. Only kernel process exit orders this check.
    events = poll()
    events.register(handle, POLLIN)
    assert events.poll(), f'{name} did not exit'


def assert_gc_exited(handle, name):
    events = poll()
    events.register(handle, POLLIN)
    assert events.poll(0), f'{name} still running after CLI exit'


def kill_gc_fixture(handle):
    try:
        signal.pidfd_send_signal(handle.fileno(), signal.SIGKILL)
    except ProcessLookupError:
        pass
    await_gc_exit(handle, 'fixture process after teardown')


def finish_gc(process, handle):
    await_gc_exit(handle, 'cancelled GC CLI')
    return finish(process)


def leader_first_cancellation(mode):
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready, release = fixture.base / 'ready', fixture.base / 'release'
        exited, observed = fixture.base / 'exited', fixture.base / 'observed'
        os.mkfifo(ready)
        identity = fixture.base / 'child.pid'
        late_address = str(fixture.base / 'replacement.sock')
        git_identity = fixture.base / 'git.group'
        missing_anchor = fixture.base / 'missing.anchor'
        git_exited = fixture.base / 'git.exited'
        os.mkfifo(git_exited)
        os.mkfifo(release)
        cleanup_ready = fixture.base / 'cleanup.ready'
        os.mkfifo(cleanup_ready)
        # The child's release pipe separates its lifetime from its parent's. The
        # closing of stdout/stderr cannot stand in for finishing cancellation.
        shim = f"""#!/usr/bin/env python3
import os, signal, socket, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
Path({str(git_identity)!r}).write_text(f'{{os.getpid()}} {{os.getpgrp()}}')
signal.pthread_sigmask(signal.SIG_BLOCK, {{signal.SIGTERM}})
if os.fork():
    signal.sigwait({{signal.SIGTERM}})
    os._exit(0)
os.close(1)
os.close(2)
if {mode!r} == 'cooperative':
    read_end, write_end = os.pipe()
    sibling = os.fork()
    if not sibling:
        os.close(write_end)
        os.read(read_end, 1)
        os._exit(0)
    os.close(read_end)
with open({str(release)!r}, 'rb', buffering=0) as gate:
    Path({str(identity)!r}).write_text(str(os.getpid()))
    Path({str(ready)!r}).write_text('ready\\n')
    if {mode!r} != 'fork before TERM':
        signal.sigwait({{signal.SIGTERM}})
    command = gate.read(1)
    if command == b'd':
        # The inventory shrinks before the next poll. Keep this helper alive
        # with the default disposition, just as a one-shot handler can do.
        os.close(write_end)
        os.waitpid(sibling, 0)
        while signal.sigtimedwait({{signal.SIGTERM}}, 0) is not None:
            pass
        signal.signal(signal.SIGTERM, signal.SIG_DFL)
        signal.pthread_sigmask(signal.SIG_UNBLOCK, {{signal.SIGTERM}})
        Path({str(cleanup_ready)!r}).write_bytes(b'a')
        gate.read(1)
    if command == b'f':
        registered, confirm = os.pipe()
        child = os.fork()
        if child:
            os.close(registered)
            # This parent owns the child and has never reaped it. The socket
            # retains its kernel handle even if the replacement later exits.
            with socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as report, os.fdopen(os.pidfd_open(child), 'rb') as owned:
                report.connect({late_address!r})
                socket.send_fds(report, [b'R'], [owned.fileno()])
            os.write(confirm, b'r')
            os._exit(0)
        os.close(confirm)
        if os.read(registered, 1) != b'r':
            os._exit(0)
        os.close(registered)
        signal.sigwait({{signal.SIGTERM}})
        if {mode!r} == 'fork before TERM':
            signal.signal(signal.SIGTERM, signal.SIG_DFL)
            signal.pthread_sigmask(signal.SIG_UNBLOCK, {{signal.SIGTERM}})
            Path({str(cleanup_ready)!r}).write_bytes(b'a')
            gate.read(1)
Path({str(exited)!r}).write_text('finished TERM')
os._exit(0)
"""
        fixture.shimmed('git', shim)
        if mode == 'fork before TERM':
            real_pgrep = shutil.which('pgrep')
            fixture.shimmed('pgrep', f"""#!/usr/bin/env python3
import os, subprocess, sys
from pathlib import Path
from select import POLLIN, poll
selected = Path({str(fixture.base / 'first.selection')!r})
if sys.argv[1:2] == ['-g'] and not selected.exists():
    snapshot = subprocess.run([{real_pgrep!r}, *sys.argv[1:]], capture_output=True)
    selected.touch()
    # Hold the observed parent at its gate while acquiring its identity.
    with os.fdopen(os.pidfd_open(int(Path({str(identity)!r}).read_text())), 'rb') as parent:
        events = poll()
        events.register(parent, POLLIN)
        Path({str(release)!r}).write_bytes(b'f')
        assert events.poll(), 'replacement parent failed to exit'
    sys.stdout.buffer.write(snapshot.stdout)
    sys.exit(snapshot.returncode)
os.execv({real_pgrep!r}, [{real_pgrep!r}, *sys.argv[1:]])
""")
        real_ps = shutil.which('ps')
        # The first group snapshot observes the live child; the second
        # releases it. A CLI that returns early leaves no completion record.
        env = fixture.shimmed('ps', f"""#!/usr/bin/env python3
import os, sys
from pathlib import Path
from select import POLLIN, poll
if sys.argv[-4:] == ['-o', 'pgid=', '-o', 'stat=']:
    # Wait for Git's exit before checking that the group leader's ID is
    # still reserved throughout cancellation. No PID reuse is necessary.
    _, group = map(int, Path({str(git_identity)!r}).read_text().split())
    first = not Path({str(observed)!r}).exists()
    if first:
        with open({str(git_exited)!r}, 'rb', buffering=0) as ack:
            assert ack.read(1) == b'x'
        Path({str(observed)!r}).touch()
    try:
        anchored = os.getpgid(group) == group
    except ProcessLookupError:
        anchored = False
    if not anchored:
        Path({str(missing_anchor)!r}).touch()
    if {mode!r} == 'unreadable':
        sys.exit(2)
    if not first:
        if {mode!r} == 'fork before TERM':
            second = Path({str(fixture.base / 'second.observation')!r})
            if second.exists():
                Path({str(release)!r}).write_bytes(b'r')
            second.touch()
        elif {mode!r} != 'late fork':
            Path({str(release)!r}).write_bytes(b'r')
    else:
        if {mode!r} == 'fork before TERM':
            assert Path({str(cleanup_ready)!r}).read_bytes() == b'a'
        if {mode!r} == 'cooperative':
            Path({str(release)!r}).write_bytes(b'd')
            assert Path({str(cleanup_ready)!r}).read_bytes() == b'a'
        if {mode!r} == 'late fork':
            # pgrep already selected the child. Order its fork and exit
            # before returning its exited state for that snapshot.
            pid = int(Path({str(identity)!r}).read_text())
            group = os.getpgid(pid)
            with os.fdopen(os.pidfd_open(pid), 'rb') as original:
                events = poll()
                events.register(original, POLLIN)
                Path({str(release)!r}).write_bytes(b'f')
                events.poll()
            print(group, 'Z')
            sys.exit(0)
os.execv({real_ps!r}, [{real_ps!r}, *sys.argv[1:]])
""")
        def receive_replacement(replacements):
            try:
                _, handles, _, _ = socket.recv_fds(replacements, 1, 1)
            except BlockingIOError:
                return None
            handle, = handles
            return os.fdopen(handle, 'rb')

        with (socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM) as replacements,
              os.fdopen(os.open(release, os.O_RDWR), 'wb', buffering=0) as gate,
              os.fdopen(os.open(git_exited, os.O_RDWR), 'wb', buffering=0) as exit_ack):
            replacements.bind(late_address)
            replacements.setblocking(False)
            process = start(fixture, ['gc', '--offline'], env)
            try:
                until_ready(process, ready)
                with (os.fdopen(os.pidfd_open(int(identity.read_text())), 'rb') as child_exit,
                      os.fdopen(os.pidfd_open(process.pid), 'rb') as cli_exit):
                    late = None
                    try:
                        scratch, = fixture.base.glob('git-locks-gc.*')
                        git_pid, group = map(int, git_identity.read_text().split())
                        with os.fdopen(os.pidfd_open(git_pid), 'rb') as git_exit:
                            process.terminate()
                            await_gc_exit(git_exit, 'Git leader')
                            exit_ack.write(b'x')
                        detail = one_error(finish_gc(process, cli_exit), 'store-write')['detail']
                        assert 'cancelled' in detail and not scratch.exists(), detail
                        if mode in ('late fork', 'fork before TERM'):
                            late = receive_replacement(replacements)
                            assert late is not None, 'replacement never transferred its pidfd'
                            assert_gc_exited(late, 'replacement after cancellation')
                        if mode == 'late fork':
                            assert 'did not exit after TERM; requested SIGKILL' in detail, detail
                        elif mode == 'unreadable':
                            assert 'could not inspect' in detail and 'SIGKILL' in detail, detail
                            assert_gc_exited(child_exit, 'child after group inspection failed')
                        else:
                            assert exited.exists(), 'CLI returned while a group member was still running'
                            assert 'SIGKILL' not in detail, detail
                    finally:
                        # Functional checks above already consumed their evidence.
                        # A broken CLI may leave a helper in sigwait; a FIFO byte
                        # cannot wake that helper. Signal only the owned identities.
                        kill_gc_fixture(child_exit)
                        # The original has now exited and can publish no more
                        # handles. Release a replacement even if the original
                        # was interrupted between its fork and send_fds.
                        gate.write(b'x')
                        if late is None:
                            late = receive_replacement(replacements)
                        if late is not None:
                            with late:
                                kill_gc_fixture(late)
            finally:
                stop(process)
        # Releasing an unsignalled child would let it finish its handler.
        assert exited.exists() == (mode not in ('unreadable', 'late fork'))
        if CLI == REFERENCE:
            assert git_pid != group, 'Bash must keep a separate GC group anchor'
        assert not missing_anchor.exists(), 'GC group lost its ownership anchor during cancellation'


@case('GC cancellation waits for a child that handles TERM after Git exits')
def _():
    leader_first_cancellation('wait')


@case('GC cancellation sends KILL and reports an unreadable process group')
def _():
    leader_first_cancellation('unreadable')


@case('GC cancellation observes a replacement child after a zombie-only snapshot')
def _():
    leader_first_cancellation('late fork')


@case('GC lets an existing TERM handler finish when another member exits')
def _():
    leader_first_cancellation('cooperative')



@case('a GC helper forked before the broadcast finishes its first TERM handler')
def _():
    leader_first_cancellation('fork before TERM')


@case('GC cancellation kills a stopped repack and removes scratch')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready = fixture.base / 'stopped'
        os.mkfifo(ready)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
child = os.fork()
if child == 0:
    os.kill(os.getpid(), signal.SIGSTOP)
    os._exit(1)
_, status = os.waitpid(child, os.WUNTRACED)
assert os.WIFSTOPPED(status) and os.WSTOPSIG(status) == signal.SIGSTOP
signal.signal(signal.SIGTERM, signal.SIG_IGN)
Path({str(ready)!r}).write_text(f'{{os.getpid()}} {{child}}' + '\\n')
signal.pause()
""")
        # A broken poller reaches the 51st observation, where an inspection
        # error lets it complete its existing fail-closed path. This separates
        # a genuine TERM grace expiry from the test's containment control.
        observations = fixture.base / 'observations'
        group_id = fixture.base / 'group-id'
        after_kill = fixture.base / 'after-kill'
        real_ps = shutil.which('ps')
        env = fixture.shimmed('ps', f"""#!/usr/bin/env python3
import os, sys
from pathlib import Path
group = Path({str(group_id)!r})
post = Path({str(after_kill)!r})
if '-A' in sys.argv and sys.argv[-6:] == ['-o', 'pid=', '-o', 'stat=', '-o', 'pgid='] and group.exists():
    # Hold one observation in the running state after escalation, then
    # return the real kernel table. CLI exit must follow both observations.
    with post.open('ab') as stream:
        stream.write(b'x')
    if post.stat().st_size == 1:
        leader = group.read_text()
        # A process-only snapshot contains just the exited thread-group leader.
        print(leader, 'Z', leader)
        if '-L' in sys.argv:
            print(leader, 'R', leader)
        sys.exit(0)
if sys.argv[-4:] == ['-o', 'pgid=', '-o', 'stat=']:
    if not group.exists():
        group.write_text(str(os.getpgid(int(sys.argv[sys.argv.index('-p') + 1].split(',')[0]))))
    if '-L' in sys.argv:
        Path({str(fixture.base / 'thread-observation')!r}).touch()
    count = Path({str(observations)!r})
    with count.open('ab') as stream:
        stream.write(b'x')
    if count.stat().st_size > 50:
        sys.exit(2)
os.execv({real_ps!r}, [{real_ps!r}, *sys.argv[1:]])
""")
        process = start(fixture, ['gc', '--offline'], env)
        try:
            parent, child = map(int, until_ready(process, ready).split())
            with (os.fdopen(os.pidfd_open(parent), 'rb') as parent_exit,
                  os.fdopen(os.pidfd_open(child), 'rb') as child_exit,
                  os.fdopen(os.pidfd_open(process.pid), 'rb') as cli_exit):
                try:
                    scratch, = fixture.base.glob('git-locks-gc.*')
                    process.terminate()
                    detail = one_error(finish_gc(process, cli_exit), 'store-write')['detail']
                    assert 'did not exit after TERM; requested SIGKILL' in detail and not scratch.exists(), detail
                    assert after_kill.exists() and after_kill.stat().st_size >= 2, 'CLI skipped live state after SIGKILL'
                    assert observations.stat().st_size <= 50
                    assert (fixture.base / 'thread-observation').exists(), 'GC polled only process leaders'
                    events = poll()
                    events.register(child_exit, POLLIN)
                    assert events.poll(0), 'CLI exited before the stopped child'
                finally:
                    try:
                        kill_gc_fixture(child_exit)
                    finally:
                        kill_gc_fixture(parent_exit)
        finally:
            stop(process)


def omit_tools(fixture, excluded):
    tools = fixture.base / 'tools'
    tools.mkdir()
    for directory in map(Path, fixture.env['PATH'].split(os.pathsep)):
        if directory.is_dir():
            for tool in directory.iterdir():
                entry = tools / tool.name
                if tool.name not in excluded and tool.is_file() and not entry.is_symlink():
                    entry.symlink_to(tool.resolve())
    fixture.env['PATH'] = str(tools)
    assert all(shutil.which(name, path=str(tools)) is None for name in excluded)


@case('ordinary offline GC succeeds with pgrep absent from PATH')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        omit_tools(fixture, {'pgrep'})
        maintained(fixture, 'no pgrep')


@case('GC refuses before store mutation when process inspection is unavailable')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        before = tree_state(fixture.store)
        omit_tools(fixture, {'ps', 'pgrep'})
        result = subprocess.run([CLI, 'gc', '--offline'], env=fixture.env, cwd=fixture.cwd,
                                capture_output=True, text=True, check=False)
        assert tree_state(fixture.store) == before, 'refused after modifying the store'
        detail = one_error(result, 'store-write')['detail']
        assert 'nothing was written' in detail, detail


@case('forced GC handoff preserves escalation and failed exit confirmation')
def _():
    for cancel in (False, True):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
            selected = fixture.base / 'handoff-inspection'
            ready, release = fixture.base / 'forcing', fixture.base / 'release'
            os.mkfifo(ready)
            os.mkfifo(release)
            fixture.shimmed('pgrep', f"""#!/bin/sh
: > '{selected}'
exit 2
""")
            real_ps = shutil.which('ps')
            env = fixture.shimmed('ps', f"""#!/bin/sh
if [ -e '{selected}' ]; then
    echo ready > '{ready}'
    read -r ack < '{release}'
    exit 2
fi
exec '{real_ps}' "$@"
""")
            process = start(fixture, ['gc', '--offline'], env)
            try:
                until_ready(process, ready)
                if cancel:
                    process.terminate()
                release.write_text('continue\n')
                detail = one_error(finish(process), 'store-write')['detail']
                assert ('cancelled' in detail) == cancel, detail
                assert 'requested SIGKILL' in detail and 'could not confirm GC group exit' in detail, detail
                assert not list(fixture.base.glob('git-locks-gc.*'))
            finally:
                stop(process)


@case('cancelling a stopped GC leader with no children escalates and removes scratch')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready = fixture.base / 'leader-ready'
        os.mkfifo(ready)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signal.signal(signal.SIGTERM, signal.SIG_IGN)
Path({str(ready)!r}).write_text(str(os.getpid()) + '\\n')
os.kill(os.getpid(), signal.SIGSTOP)
signal.pause()
""")
        process = start(fixture, ['gc', '--offline'], env)
        try:
            leader = int(until_ready(process, ready))
            with (os.fdopen(os.pidfd_open(leader), 'rb') as leader_exit,
                  os.fdopen(os.pidfd_open(process.pid), 'rb') as cli_exit):
                try:
                    scratch, = fixture.base.glob('git-locks-gc.*')
                    # The shim has no children and cannot resume itself.
                    # Wait for the kernel's stop state before sending TERM.
                    stat = Path('/proc', str(leader), 'stat')
                    while stat.read_text().rsplit(')', 1)[1].split()[0] != 'T':
                        os.sched_yield()
                    process.terminate()
                    detail = one_error(finish_gc(process, cli_exit), 'store-write')['detail']
                    assert 'did not exit after TERM; requested SIGKILL' in detail and not scratch.exists(), detail
                    assert_gc_exited(leader_exit, 'stopped GC leader')
                finally:
                    kill_gc_fixture(leader_exit)
        finally:
            stop(process)


def stopped_bash_anchor():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        gate = fixture.base / 'handoff'
        ready = fixture.base / 'handoff.ready'
        group = fixture.base / 'group'
        os.mkfifo(ready)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, sys
from pathlib import Path
if 'gc' in sys.argv[1:]:
    Path({str(group)!r}).write_text(str(os.getpgrp()))
os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
""")
        env['GIT_LOCKS_PAUSE_AT_GC_HANDOFF'] = str(gate)
        process = start(fixture, ['gc', '--offline'], env)
        try:
            until_ready(process, ready)
            leader = int(group.read_text())
            with os.fdopen(os.pidfd_open(leader), 'rb') as anchor:
                try:
                    # Git has exited; the handoff gate holds the anchor's pipe.
                    assert os.getpgid(leader) == leader
                    os.killpg(leader, signal.SIGSTOP)
                    stat = Path('/proc', str(leader), 'stat')
                    while stat.read_text().rsplit(')', 1)[1].split()[0] != 'T':
                        os.sched_yield()
                    process.terminate()
                    gate.touch()
                    detail = one_error(finish(process), 'store-write')['detail']
                    assert 'cancelled' in detail and not list(fixture.base.glob('git-locks-gc.*')), detail
                    events = poll()
                    events.register(anchor, POLLIN)
                    assert events.poll(0), 'CLI returned while the anchor remained stopped'
                finally:
                    gate.touch()
                    kill_gc_fixture(anchor)
        finally:
            stop(process)


def stopped_starting_anchor():
    for phase, stopped in (('BEFORE_LAUNCH', True), ('BEFORE_READY', True), ('BEFORE_LAUNCH', False), ('BEFORE_READY', False)):
        with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
            fixture = Store(Path(tmp))
            fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
            gate, ready = fixture.base / 'starting', fixture.base / 'starting.ready'
            os.mkfifo(gate)
            os.mkfifo(ready)
            env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signal.pause()
""")
            env['GIT_LOCKS_GC_' + phase] = str(gate)
            sent = fixture.base / 'coordinator-signals'
            if not stopped and phase == 'BEFORE_LAUNCH':
                # Record the builtin dispatch without allocating or reusing a
                # process ID. Real signals still go to this isolated fixture.
                trace = fixture.base / 'trace-kill.sh'
                trace.write_text(f"""kill() {{
  local IFS=' '
  printf '%s\\n' "$*" >> '{sent}'
  builtin kill "$@"
}}
""")
                env['BASH_ENV'] = str(trace)
            process = start(fixture, ['gc', '--offline'], env)
            handles = []
            try:
                anchor, git_pid = map(int, until_ready(process, ready).split())
                assert (git_pid == 0) == (phase == 'BEFORE_LAUNCH')
                for pid in (anchor, git_pid):
                    if pid:
                        handles.append(os.fdopen(os.pidfd_open(pid), 'rb'))
                # This gate uses only Bash builtins. Before launch the stopped
                # group is exactly the anchor, and before ready it also owns Git.
                assert os.getpgid(anchor) == anchor
                if stopped:
                    os.killpg(anchor, signal.SIGSTOP)
                    for pid in filter(None, (anchor, git_pid)):
                        stat = Path('/proc', str(pid), 'stat')
                        while stat.read_text().rsplit(')', 1)[1].split()[0] != 'T':
                            os.sched_yield()
                # Keep the test gate accessible even if a broken coordinator
                # kills its reader. Git exit allows the runnable anchor to
                # acknowledge startup while cancellation is still settling.
                with os.fdopen(os.open(gate, os.O_RDWR), 'wb', buffering=0) as release:
                    process.terminate()
                    if not stopped and git_pid:
                        await_gc_exit(handles[1], 'TERM-cooperative Git during startup')
                        release.write(b'continue\n')
                result = one_error(finish(process), 'store-write')
                assert 'cancelled' in result['detail'] and not list(fixture.base.glob('git-locks-gc.*')), result
                if not stopped and git_pid:
                    assert 'SIGKILL' not in result['detail'], result
                elif not stopped:
                    assert sent.read_text().splitlines() == ['-KILL %?GC_ANCHOR'], sent.read_text()
                for handle in handles:
                    events = poll()
                    events.register(handle, POLLIN)
                    assert events.poll(0), f'{phase} left a group member alive'
            finally:
                for handle in handles:
                    with handle:
                        kill_gc_fixture(handle)
                stop(process)


def partial_start_acknowledgement():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready, release = fixture.base / 'prefix-written', fixture.base / 'continue'
        os.mkfifo(ready)
        os.mkfifo(release)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signal.pause()
""")
        split = fixture.base / 'split-ready.sh'
        split.write_text(f"""printf() {{
  if [[ $1 == 'ready\\n' && -n ${{git_pid:-}} ]]; then
    builtin printf r
    builtin printf '%s %s\\n' "$BASHPID" "$git_pid" > '{ready}'
    IFS= read -r _ < '{release}'
    builtin printf 'eady\\n'
  else
    builtin printf "$@"
  fi
}}
""")
        env['BASH_ENV'] = str(split)
        process = start(fixture, ['gc', '--offline'], env)
        handles = []
        try:
            anchor, git_pid = map(int, until_ready(process, ready).split())
            for pid in (anchor, git_pid):
                handles.append(os.fdopen(os.pidfd_open(pid), 'rb'))
            # The writer sent exactly one byte before publishing the fixture
            # record. FIONREAD reaching zero proves the CLI consumed it.
            with (os.fdopen(os.open(f'/proc/{anchor}/fd/1', os.O_RDONLY | os.O_NONBLOCK), 'rb') as pipe,
                  os.fdopen(os.open(release, os.O_RDWR), 'wb', buffering=0) as gate):
                available = array.array('i', [0])
                while True:
                    fcntl.ioctl(pipe, termios.FIONREAD, available)
                    if available[0] == 0:
                        break
                    os.sched_yield()
                process.terminate()
                await_gc_exit(handles[1], 'TERM-cooperative Git after acknowledgement prefix')
                gate.write(b'continue\n')
            detail = one_error(finish(process), 'store-write')['detail']
            assert 'cancelled' in detail and 'SIGKILL' not in detail, detail
            assert not list(fixture.base.glob('git-locks-gc.*'))
        finally:
            for handle in handles:
                with handle:
                    kill_gc_fixture(handle)
            stop(process)


def await_pipe_read(process, exited):
    """The CLI is blocked reading a pipe. A CLI that returned instead fails here, while Git is still held."""
    events = poll()
    events.register(exited, POLLIN)
    while True:
        assert not events.poll(0), 'the CLI returned while Git still ran'
        state = Path('/proc', str(process.pid), 'stat').read_text().rsplit(')', 1)[1].split()[0]
        wchan = Path('/proc', str(process.pid), 'wchan').read_text()
        # Kernels before 5.6 call it pipe_wait. One that hides wait channels answers 0; sleeping is then the best evidence there is.
        if state == 'S' and (wchan == '0' or 'pipe_read' in wchan or 'pipe_wait' in wchan):
            return
        os.sched_yield()


def lost_starting_anchor(cancel, started=False):
    """Killing the anchor after it forked Git must not let the CLI return while Git runs (#526)."""
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        gate, ready = fixture.base / 'starting', fixture.base / 'starting.ready'
        release = fixture.base / 'release-git'
        for fifo in (gate, ready, release):
            os.mkfifo(fifo)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, sys
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
with open({str(release)!r}, 'rb', buffering=0) as gate:
    gate.read(1)
""")
        env['GIT_LOCKS_GC_BEFORE_READY'] = str(gate)
        with os.fdopen(os.open(release, os.O_RDWR), 'wb', buffering=0) as release_git:
            process = start(fixture, ['gc', '--offline'], env)
            try:
                anchor, git_pid = map(int, until_ready(process, ready).split())
                with (os.fdopen(os.pidfd_open(anchor), 'rb') as anchor_exit,
                      os.fdopen(os.pidfd_open(git_pid), 'rb') as git_exit,
                      os.fdopen(os.pidfd_open(process.pid), 'rb') as cli_exit):
                    try:
                        if started:
                            # Asleep at the gate, the anchor shows whether this kernel names what it waits in.
                            while Path('/proc', str(anchor), 'stat').read_text().rsplit(')', 1)[1].split()[0] != 'S':
                                os.sched_yield()
                            named = Path('/proc', str(anchor), 'wchan').read_text() != '0'
                            gate.write_text('go\n')
                            while named and Path('/proc', str(anchor), 'wchan').read_text() != 'do_wait':
                                os.sched_yield()
                        signal.pidfd_send_signal(anchor_exit.fileno(), signal.SIGKILL)
                        await_gc_exit(anchor_exit, 'killed anchor')
                        # The CLI has seen the loss once it reaps the anchor.
                        while Path('/proc', str(anchor)).exists():
                            os.sched_yield()
                        if cancel:
                            process.terminate()
                        else:
                            await_pipe_read(process, cli_exit)
                            release_git.write(b'x')
                        await_gc_exit(cli_exit, 'GC CLI after losing its anchor')
                        assert_gc_exited(git_exit, 'Git after its anchor was lost')
                        detail = one_error(finish(process), 'store-write')['detail']
                        assert ('cancelled' in detail) == cancel, detail
                        assert 'SIGKILL' not in detail, detail
                        if started and named:
                            assert 'exited before it reported the status of git gc' in detail, detail
                        assert 'git gc exited' not in detail, 'the CLI invented a status for Git: ' + detail
                        assert not list(fixture.base.glob('git-locks-gc.*'))
                    finally:
                        kill_gc_fixture(git_exit)
            finally:
                stop(process)


def stalled_inspector(tool, once=False, interrupt=False, closed=False):
    """An inspector that never answers cannot withhold TERM, the escalation or the CLI's own exit (#526).

    With `closed`, it ends its output first, so only its exit is missing.
    """
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        ready, never, stalled = fixture.base / 'ready', fixture.base / 'never', fixture.base / 'stalled'
        identity, receipt = fixture.base / 'git.pid', fixture.base / 'term'
        os.mkfifo(ready)
        os.mkfifo(never)
        real = shutil.which(tool)
        # Preflight runs the real tool: the stand-in stalls once Git has started, in its own process,
        # so its recorded ID shows whether the CLI ended it. `once` leaves every later lookup working.
        fixture.shimmed(tool, f"""#!/bin/sh
if [ -e '{identity}' ] && {{ [ {int(once)} = 0 ] || [ ! -e '{stalled}' ]; }}; then
    echo $$ >> '{stalled}'
    [ {int(once)} = 0 ] || echo stalled > '{ready}'
    [ {int(closed)} = 0 ] || exec >&-
    read -r _ < '{never}'
fi
exec '{real}' "$@"
""")
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
if {once}:
    # Git succeeds; the lookup that confirms its helpers are gone stalls.
    Path({str(identity)!r}).write_text(str(os.getpid()))
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signal.pthread_sigmask(signal.SIG_BLOCK, {{signal.SIGTERM}})
Path({str(identity)!r}).write_text(str(os.getpid()))
Path({str(ready)!r}).write_text('ready\\n')
signal.sigwait({{signal.SIGTERM}})
Path({str(receipt)!r}).write_text('TERM')
signal.pause()
""")
        if interrupt:
            # A suite started in the background inherits an ignored INT, which the CLI would honor.
            signal.signal(signal.SIGINT, signal.default_int_handler)
        process = start(fixture, ['gc', '--offline'], env)
        try:
            until_ready(process, ready)
            if once:
                if interrupt:
                    os.killpg(process.pid, signal.SIGINT)  # as a terminal's Ctrl-C reaches the CLI's whole group
                else:
                    process.terminate()
                detail = one_error(finish(process), 'store-write')['detail']
                assert 'cancelled' in detail and 'SIGKILL' not in detail, detail
            else:
                with os.fdopen(os.pidfd_open(int(identity.read_text())), 'rb') as git_exit:
                    try:
                        process.terminate()
                        detail = one_error(finish(process), 'store-write')['detail']
                        assert_gc_exited(git_exit, 'Git after its inspector stalled')
                    finally:
                        kill_gc_fixture(git_exit)
                assert receipt.exists(), 'the stalled inspector withheld TERM'
                assert 'could not inspect the remaining GC group; requested SIGKILL' in detail, detail
                assert ('could not confirm GC group exit' in detail) == (tool == 'ps'), detail
            assert not list(fixture.base.glob('git-locks-gc.*'))
            for pid in stalled.read_text().split():
                assert not Path('/proc', pid).exists(), f'{tool} {pid} outlived the CLI'
        finally:
            stop(process)


def lost_inspector_status():
    """An inspector that always ends with 255, Bash's lost status, is refused instead of asked forever."""
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        env = fixture.shimmed('ps', '#!/bin/sh\nexit 255\n')
        process = start(fixture, ['gc', '--offline'], env)
        try:
            detail = one_error(finish(process), 'store-write')['detail']
        finally:
            stop(process)
        assert detail == 'cannot inspect GC process groups with ps; nothing was written', detail


case('an inspector that always loses its status is refused')(lost_inspector_status)
case('a stalled pgrep cannot withhold TERM or escalation')(lambda: stalled_inspector('pgrep'))
case('a stalled ps cannot withhold escalation')(lambda: stalled_inspector('ps'))
case('a pgrep that ends its output and stalls cannot withhold TERM')(lambda: stalled_inspector('pgrep', closed=True))
case('a ps that ends its output and stalls cannot withhold escalation')(lambda: stalled_inspector('ps', closed=True))
case('Ctrl-C during a lookup cancels instead of failing the inspection')(
    lambda: stalled_inspector('pgrep', once=True, interrupt=True))
case('cancellation interrupts a lookup that stalls after Git exits')(lambda: stalled_inspector('pgrep', once=True))


if CLI == REFERENCE:
    case('Bash waits for Git to exit after its starting anchor is killed')(lambda: lost_starting_anchor(False))
    case('Bash cancels Git after its starting anchor is killed')(lambda: lost_starting_anchor(True))
    case('Bash reports an unknown status when its waiting anchor is killed')(lambda: lost_starting_anchor(False, started=True))
    case('Bash cancellation reaps a stopped anchor after Git exits')(stopped_bash_anchor)
    case('Bash cancels the owned job or group before startup acknowledgement')(stopped_starting_anchor)
    case('Bash cancellation accepts a partially consumed startup acknowledgement')(partial_start_acknowledgement)


def gc_exit_during_cancellation(handoff=False):
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        fixture.ok('claim', '--job', 'keep', '--holder', 'alice', 'dir/file')
        before_wait = fixture.base / 'before-wait'
        wait_ready = fixture.base / 'before-wait.ready'
        helper_ready = fixture.base / 'helper-ready'
        release_git = fixture.base / 'release-git'
        term_received = fixture.base / 'helper-term'
        helper_pid = fixture.base / 'helper-pid'
        inspected = fixture.base / 'live-inspection'
        released = fixture.base / 'released-after-inspection'
        helper_done = fixture.base / 'helper-completed'
        for path in (wait_ready, helper_ready, release_git):
            os.mkfifo(path)
        env = fixture.shimmed('git', f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv({REAL_GIT!r}, [{REAL_GIT!r}, *sys.argv[1:]])
signal.pthread_sigmask(signal.SIG_BLOCK, {{signal.SIGTERM, signal.SIGUSR1}})
if os.fork() == 0:
    Path({str(helper_ready)!r}).write_text(f'{{os.getppid()}} {{os.getpid()}}\\n')
    signal.sigwait({{signal.SIGTERM}})
    Path({str(term_received)!r}).touch()
    signal.sigwait({{signal.SIGUSR1}})
    Path({str(helper_done)!r}).touch()
    os._exit(0)
with open({str(release_git)!r}, 'rb', buffering=0) as gate:
    assert gate.read(1) == b'x'
os._exit(0)
""")
        # Only the second liveness inspection can release the helper. An early
        # CLI return therefore leaves a live helper regardless of scheduling.
        real_ps = shutil.which('ps')
        env = fixture.shimmed('ps', f"""#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
target = Path({str(helper_pid)!r})
term_seen = Path({str(term_received)!r})
if term_seen.exists() and '-p' in sys.argv and sys.argv[-4:] == ['-o', 'pgid=', '-o', 'stat=']:
    pid = int(target.read_text())
    if str(pid) in sys.argv[sys.argv.index('-p') + 1].split(','):
        seen = Path({str(inspected)!r})
        released = Path({str(released)!r})
        if not seen.exists():
            seen.touch()
        elif not released.exists():
            os.kill(pid, signal.SIGUSR1)
            released.touch()
os.execv({real_ps!r}, [{real_ps!r}, *sys.argv[1:]])
""")
        env['GIT_LOCKS_PAUSE_AT_GC_HANDOFF' if handoff else 'GIT_LOCKS_PAUSE_BEFORE_GC_WAIT'] = str(before_wait)
        with (os.fdopen(os.open(wait_ready, os.O_RDWR), 'rb', buffering=0) as paused,
              os.fdopen(os.open(helper_ready, os.O_RDWR), 'rb', buffering=0) as identities,
              os.fdopen(os.open(release_git, os.O_RDWR), 'wb', buffering=0) as git_gate):
            process = start(fixture, ['gc', '--offline'], env)
            try:
                with os.fdopen(os.pidfd_open(process.pid), 'rb') as cli_exit:
                    events = poll()
                    events.register(identities, POLLIN)
                    events.register(cli_exit, POLLIN)
                    assert identities.fileno() in dict(events.poll()), 'CLI exited before GC shim started'
                    parent, helper = map(int, identities.readline().split())
                    helper_pid.write_text(str(helper))
                    with (os.fdopen(os.pidfd_open(parent), 'rb') as git_exit,
                          os.fdopen(os.pidfd_open(helper), 'rb') as helper_exit):
                        try:
                            if handoff:
                                git_gate.write(b'x')
                                await_gc_exit(git_exit, 'independently exiting Git leader')
                            events.unregister(identities)
                            events.register(paused, POLLIN)
                            assert paused.fileno() in dict(events.poll()), 'CLI exited before GC wait gate opened'
                            assert paused.readline() == b'ready\n', 'GC wait gate did not open'
                            process.terminate()
                            if not handoff:
                                git_gate.write(b'x')
                                await_gc_exit(git_exit, 'independently exiting Git leader')
                            before_wait.touch()
                            await_gc_exit(cli_exit, 'cancelled GC CLI')
                            helper_state = poll()
                            helper_state.register(helper_exit, POLLIN)
                            assert helper_state.poll(0), 'CLI returned with the GC helper still alive'
                            detail = one_error(finish(process), 'store-write')['detail']
                            assert 'cancelled' in detail and 'SIGKILL' not in detail, detail
                            assert helper_done.exists(), 'helper did not finish cooperative cancellation'
                        finally:
                            before_wait.touch()
                            try:
                                kill_gc_fixture(helper_exit)
                            finally:
                                kill_gc_fixture(git_exit)
            finally:
                stop(process)


@case('cancellation at the GC handoff releases a live helper before returning')
def _():
    gc_exit_during_cancellation(handoff=True)


if options.rust_gc_wait:
    case('Rust handles cancellation before reaping an independently exited Git leader')(gc_exit_during_cancellation)


@case('a writer that moves the root before publication stops maintenance before any pruning')
def _():
    with tempfile.TemporaryDirectory(prefix='locks-maintenance-') as tmp:
        fixture = Store(Path(tmp))
        churn(fixture, 1, races=False)
        unreachable = rows(fixture.ok('store', '--objects').stdout)[0]['objects']['unreachable']
        gate, ready = fixture.base / 'gate', fixture.base / 'gate.ready'
        os.mkfifo(ready)
        process = start(fixture, ['gc', '--offline'], dict(fixture.env, GIT_LOCKS_PAUSE_BEFORE_COMMIT=str(gate)))
        try:
            until_ready(process, ready)
            fixture.ok('claim', '--job', 'late', '--holder', 'lee', 'late.md')
            moved = git(fixture.store, 'rev-parse', 'refs/locks/state')
            gate.write_text('')
        except BaseException:
            stop(process)
            raise
        result = finish(process)
        assert 'root moved' in one_error(result, 'store-write')['detail']
        assert git(fixture.store, 'rev-parse', 'refs/locks/state') == moved
        assert rows(fixture.ok('store', '--objects').stdout)[0]['objects']['unreachable'] >= unreachable


print(f'store maintenance: {checks} passed; {len(failures)} failed')
assert not failures, f'{len(failures)} maintenance checks failed; see above'
