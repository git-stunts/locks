#!/usr/bin/env python3
"""Doctor reports operational impediments to writing the store apart from its structural health (#75).

Each fixture is a scratch store built by the CLI and then given one impediment by plain filesystem or Git
operations. Doctor must name the impediment in the `operational` field of its summary, keep `healthy` and
the exit status about structure only, and change nothing: the root, the object set, and the lock file's
inode, modification time and bytes are compared before and after. The active-locker case holds
`refs/locks/state.lock` with `git update-ref --stdin` and synchronizes on its `prepare: ok` line.
Nothing here sleeps or bounds a step by elapsed real time.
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
import tempfile
from contextlib import contextmanager
from unittest import TestCase

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

BASE = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
# Words doctor must not use about a lock file: it cannot know the owner is gone and never advises removal.
JUDGEMENTS = ('stale', 'dead', 'delete', 'remove', 'abandon')


def git(store, *args, data=None):
    return subprocess.check_output(['git', '--git-dir=' + str(store), *args], input=data, env=BASE).strip()


class Store:
    def __init__(self, base):
        self.base = base
        self.store = base / 'store.git'
        self.env = dict(BASE, GIT_LOCKS_STORE=str(self.store), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000')
        for args in (['claim', '--job', 'a', '--holder', 'alice', '--ttl', '300', 'a.md'],
                     ['sem', 'create', 'gpu', '--capacity', '1']):
            result = subprocess.run([CLI, *args], env=self.env, capture_output=True, check=False)
            assert result.returncode == 0, result

    def authority(self):
        return (git(self.store, 'for-each-ref', '--format=%(refname) %(objectname)'),
                git(self.store, 'cat-file', '--batch-all-objects', '--batch-check=%(objectname)'))

    def doctor(self, status=0):
        before = self.authority()
        result = subprocess.run([CLI, 'doctor'], env=self.env, capture_output=True, check=False)
        assert self.authority() == before, 'doctor changed a ref or wrote an object'
        return doctor_rows(result.returncode, result.stdout, result.stderr, status)


def doctor_rows(returncode, stdout, stderr, status=0):
    assert returncode == status and not stderr, (returncode, stdout, stderr)
    rows = [json.loads(line) for line in stdout.decode('utf-8', errors='strict').splitlines()]
    for row in rows:
        VALIDATOR.validate(row)
    summary = rows[-1]
    assert summary['event'] == 'doctor' and summary['healthy'] == (status == 0), summary
    return rows[:-1], summary


def identity(path):
    info = path.lstat()
    return info.st_ino, info.st_mtime_ns, os.readlink(path) if path.is_symlink() else path.read_bytes()


def lock_observed(summary, subject):
    assert [(o['check'], o['subject'], o['basis']) for o in summary['operational']] == \
        [('lock-file', subject, 'observed')], summary
    detail = summary['operational'][0]['detail'].lower()
    assert not any(word in detail for word in JUDGEMENTS), detail


failures = []
checks = 0
skips = 0


def case(name, *, requires_unprivileged=False):
    def wrap(function):
        global checks, skips
        if requires_unprivileged and os.geteuid() == 0:
            skips += 1
            print('SKIP', name, '(root can write directories with mode 0555)', flush=True)
            return function
        with tempfile.TemporaryDirectory(prefix='locks-doctor-op-') as tmp:
            try:
                function(Store(Path(tmp)))
                checks += 1
                print('PASS', name, flush=True)
            except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
                failures.append(name)
                print('FAIL', name, repr(error), flush=True)
        return function
    return wrap


@case('a healthy writable store has no operational observation')
def _(s):
    findings, summary = s.doctor()
    assert not findings and summary['operational'] == [], summary


@case('a packed root ref has no operational observation')
def _(s):
    git(s.store, 'pack-refs', '--all')
    assert not (s.store / 'refs/locks/state').exists(), 'the root ref was not packed'
    findings, summary = s.doctor()
    assert not findings and summary['operational'] == [], summary


for subject, kind in (('refs/locks/state.lock', 'file'), ('packed-refs.lock', 'file'),
                      ('refs/locks/state.lock', 'dangling link')):
    @case(f'a retained {subject} ({kind}) is observed and kept')
    def _(s, subject=subject, kind=kind):
        lock = s.store / subject
        if kind == 'file':
            lock.write_text('left behind\n')
            os.utime(lock, ns=(0, 0))  # an old lock file is still not called stale
        else:
            lock.symlink_to(s.base / 'nowhere')
        before = identity(lock)
        findings, summary = s.doctor()
        assert not findings, findings
        lock_observed(summary, subject)
        assert identity(lock) == before, 'doctor touched the lock file'


@contextmanager
def held_root_lock(store):
    root = git(store, 'rev-parse', 'refs/locks/state').decode()
    locker = subprocess.Popen(['git', '--git-dir=' + str(store), 'update-ref', '--stdin'], env=BASE,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        locker.stdin.write(f'start\nverify refs/locks/state {root}\nprepare\n')
        locker.stdin.flush()
        assert locker.stdout.readline() == 'start: ok\n'
        assert locker.stdout.readline() == 'prepare: ok\n'  # the lock file now exists
        lock = store / 'refs/locks/state.lock'
        yield lock
        locker.stdin.write('abort\n')
        locker.stdin.close()
        assert locker.stdout.readline() == 'abort: ok\n'
        assert locker.wait() == 0
    finally:
        if locker.poll() is None:
            locker.kill()
            locker.wait()
    assert not lock.exists()


@case('a lock held by an active ref transaction is observed and kept')
def _(s):
    with held_root_lock(s.store) as lock:
        before = identity(lock)
        findings, summary = s.doctor()
        assert not findings, findings
        lock_observed(summary, 'refs/locks/state.lock')
        assert identity(lock) == before, 'doctor touched the held lock file'


def await_policy(doctor, events):
    with os.fdopen(os.pidfd_open(doctor.pid), 'rb') as exited:
        readable, _, _ = select.select([events, exited], [], [])
    if events not in readable:
        stdout, stderr = doctor.communicate()
        raise AssertionError(('doctor exited before hook inspection', doctor.returncode, stdout, stderr))
    assert events.readline() == b'ready\n'


@case('doctor keeps a coherent snapshot across writes and observes the active locker')
def _(s):
    findings, before = s.doctor()
    assert not findings and before['operational'] == [], before
    original = s.authority()
    ready = s.base / 'doctor.ready'
    release = s.base / 'doctor.release'
    for fifo in (ready, release):
        os.mkfifo(fifo)

    shim = s.base / 'shim'
    shim.mkdir()
    wrapper = shim / 'git'
    # Both implementations inspect hook policy after loading their snapshot.
    # Gate only this Doctor; its Git command and the writers still run real Git.
    wrapper.write_text('''#!/usr/bin/python3
import os
import sys
from pathlib import Path

if sys.argv[-4:] == ['config', '--path', '--get', 'core.hooksPath']:
    try:
        Path(os.environ['DOCTOR_TOKEN']).unlink()
    except FileNotFoundError:
        os.execv(os.environ['DOCTOR_REAL_GIT'], [os.environ['DOCTOR_REAL_GIT'], *sys.argv[1:]])
    Path(os.environ['DOCTOR_READY']).write_bytes(b'ready\\n')
    with open(os.environ['DOCTOR_RELEASE'], 'rb') as gate:
        assert gate.readline() == b'go\\n'
os.execv(os.environ['DOCTOR_REAL_GIT'], [os.environ['DOCTOR_REAL_GIT'], *sys.argv[1:]])
''')
    wrapper.chmod(0o755)
    token = s.base / 'doctor.token'
    token.touch()
    environment = dict(s.env, PATH=str(shim) + os.pathsep + s.env['PATH'],
                       DOCTOR_TOKEN=str(token), DOCTOR_READY=str(ready), DOCTOR_RELEASE=str(release),
                       DOCTOR_REAL_GIT=shutil.which('git'))
    # Regular files let a repeated gate fail immediately.
    probe_ready = s.base / 'probe.ready'
    probe_release = s.base / 'probe.release'
    probe_release.write_bytes(b'go\n')
    probe = dict(environment, DOCTOR_READY=str(probe_ready), DOCTOR_RELEASE=str(probe_release),
                 DOCTOR_REAL_GIT=shutil.which('true'))
    policy = [wrapper, 'config', '--path', '--get', 'core.hooksPath']
    subprocess.run(policy, env=probe, check=True)
    assert probe_ready.read_bytes() == b'ready\n'
    probe_ready.unlink()
    subprocess.run(policy, env=probe, check=True)
    assert not probe_ready.exists(), 'second policy read reopened the gate'
    token.touch()
    with os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0) as events, \
            os.fdopen(os.open(release, os.O_RDWR), 'wb', buffering=0) as gate:
        with subprocess.Popen(['sh', '-c', 'echo out; echo diagnostic >&2; exit 7'],
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE) as early:
            with TestCase().assertRaises(AssertionError) as failure:
                await_policy(early, events)
            assert failure.exception.args == (('doctor exited before hook inspection', 7, b'out\n', b'diagnostic\n'),)
        doctor = subprocess.Popen([CLI, 'doctor'], env=environment, start_new_session=True,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            await_policy(doctor, events)
            assert s.authority() == original, 'doctor changed authority before the writers ran'

            written = original
            for writer in ('bob', 'carol'):
                result = subprocess.run([CLI, 'claim', '--job', writer, '--holder', writer, f'{writer}.md'],
                                        env=s.env, capture_output=True, check=False)
                assert result.returncode == 0 and not result.stderr, result
                previous = written
                written = s.authority()
                assert written[0] != previous[0] and set(previous[1].splitlines()) < set(written[1].splitlines()), (
                    writer, 'did not advance refs and objects', previous, written)
            with held_root_lock(s.store) as lock:
                held = identity(lock)

                gate.write(b'go\n')
                stdout, stderr = doctor.communicate()
                findings, observed = doctor_rows(doctor.returncode, stdout, stderr)
                assert not findings and observed == {**before, 'operational': observed['operational']}, observed
                lock_observed(observed, 'refs/locks/state.lock')
                assert identity(lock) == held, 'doctor touched the active writer lock'
                assert s.authority() == written, 'doctor changed the writers\' refs or objects'

        finally:
            if doctor.poll() is None:
                try:
                    os.killpg(doctor.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                doctor.wait()

    findings, after = s.doctor()
    assert not findings and after['operational'] == [], after
    assert after['basis']['records'] > before['basis']['records'], (before, after)


# The runner uses an unprivileged UID. These fixtures need chmod to deny
# access to the caller because doctor reports the caller's permissions.
for subject in ('objects', 'refs', 'refs/locks', '.'):
    @case(f'a read-only {subject} is an inferred access observation', requires_unprivileged=True)
    def _(s, subject=subject):
        directory = s.store / subject
        mode = directory.stat().st_mode
        directory.chmod(0o555)
        try:
            findings, summary = s.doctor()
        finally:
            directory.chmod(mode)
        assert not findings, findings
        assert [(o['check'], o['subject'], o['basis']) for o in summary['operational']] == \
            [('access', subject, 'inferred')], summary
        assert 'not a guarantee' in summary['operational'][0]['detail'], summary


@case('read-only object fan-out directories are inferred access observations', requires_unprivileged=True)
def _(s):
    subjects = ('objects/ab', 'objects/9f', 'objects/zz')
    for subject in subjects:
        (s.store / subject).mkdir(exist_ok=True)
    modes = [(s.store / subject, (s.store / subject).stat().st_mode) for subject in subjects]
    try:
        for directory, _ in modes:
            directory.chmod(0o555)
        findings, summary = s.doctor()
    finally:
        for directory, mode in modes:
            directory.chmod(mode)
    assert not findings, findings
    assert [(o['check'], o['subject'], o['basis']) for o in summary['operational']] == [
        ('access', 'objects/9f', 'inferred'), ('access', 'objects/ab', 'inferred'),
    ], summary


@case('an executable reference-transaction hook is an operational observation and is not run')
def _(s):
    marker = s.base / 'hook-ran'
    hook = s.store / 'hooks/reference-transaction'
    hook.parent.mkdir(exist_ok=True)
    hook.write_text(f'#!/bin/sh\ntouch "{marker}"\n')
    hook.chmod(0o755)
    inert = s.store / 'hooks/post-index-change'
    inert.write_text(f'#!/bin/sh\ntouch "{marker}"\n')
    inert.chmod(0o644)  # present but not executable: not reported
    findings, summary = s.doctor()
    assert not findings, findings
    assert summary['hooks']['executables'] == ['reference-transaction'], summary
    assert [(o['check'], o['subject'], o['basis']) for o in summary['operational']] == \
        [('hook-executable', 'reference-transaction', 'observed')], summary
    assert str(hook.parent) in summary['operational'][0]['detail'], summary
    assert not marker.exists(), 'doctor ran a hook'


@case('an undecodable root record keeps record-decodes alone beside an observation')
def _(s):
    entries = {line.split(b'\t')[1]: line.split()[:3]
               for line in git(s.store, 'ls-tree', '-r', 'refs/locks/state').splitlines()}
    bad = git(s.store, 'hash-object', '-w', '--stdin', data=b'not a lock record\n')
    index = dict(BASE, GIT_INDEX_FILE=str(s.base / 'edit.index'))
    subprocess.run(['git', '--git-dir=' + str(s.store), 'read-tree', 'refs/locks/state'], env=index, check=True)
    for name, (mode, _kind, oid) in entries.items():
        if name == b'jobs/a' or (name.startswith(b'paths/') and oid == entries[b'jobs/a'][2]):
            subprocess.run(['git', '--git-dir=' + str(s.store), 'update-index', '--cacheinfo',
                            f'{mode.decode()},{bad.decode()},{name.decode()}'], env=index, check=True)
    tree = subprocess.check_output(['git', '--git-dir=' + str(s.store), 'write-tree'], env=index).strip()
    git(s.store, 'update-ref', 'refs/locks/state', tree.decode())
    (s.store / 'packed-refs.lock').write_text('left behind\n')
    findings, summary = s.doctor(status=1)
    assert [(f['check'], f['subject']) for f in findings] == [('record-decodes', 'a')], findings
    assert summary['findings'] == 1, summary
    lock_observed(summary, 'packed-refs.lock')


print(f'doctor operational: {checks} passed; {len(failures)} failed; {skips} skipped')
raise SystemExit(bool(failures))
