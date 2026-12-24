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

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import select
import shutil
import signal
import stat
import tempfile

import jsonschema
from candidate import CANDIDATE, CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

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
        assert fifo in readable and fifo.readline().endswith(b'\n'), f'exited before {ready.name}'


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
                        until_ready(process, ready)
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
