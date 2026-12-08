#!/usr/bin/env python3
"""Store initialization is private until ready, including concurrent first use."""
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
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager

import jsonschema
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

GIT = shutil.which('git')
VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
checks = 0
failures = []


def environment(base):
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(GIT_LOCKS_STORE=str(base / 'store.git'), GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='1000000')
    return env


@contextmanager
def lock_process(env, *args):
    process = subprocess.Popen([CLI, *args], env=env, text=True, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, start_new_session=True)
    try:
        yield process
    finally:
        if process.poll() is None:
            os.killpg(process.pid, signal.SIGKILL)
            process.communicate()


def finish_lock(process):
    out, err = process.communicate(timeout=10)
    for line in (out + err).splitlines():
        try:
            VALIDATOR.validate(json.loads(line))
        except (ValueError, jsonschema.ValidationError) as error:
            raise AssertionError((process.args, process.returncode, out, err)) from error
    return subprocess.CompletedProcess(process.args[1:], process.returncode, out, err)


def locks(env, *args):
    with lock_process(env, *args) as process:
        return finish_lock(process)


@contextmanager
def gated_claim(base, env, job, path):
    ready, gate = base / f'{job}.ready', base / f'{job}.gate'
    os.mkfifo(ready)
    os.mkfifo(gate)
    env = dict(env, CLAIM_READY=str(ready), CLAIM_GATE=str(gate))
    with (os.fdopen(os.open(ready, os.O_RDWR), 'rb', buffering=0) as events,
          os.fdopen(os.open(gate, os.O_RDWR), 'wb', buffering=0) as release,
          lock_process(env, 'claim', '--job', job, '--holder', 'worker', path) as process):
        yield process, events, release


def await_ready(process, ready):
    with os.fdopen(os.pidfd_open(process.pid), 'rb') as exited:
        readable, _, _ = select.select([ready, exited], [], [])
    if ready not in readable:
        raise AssertionError(('racer exited before gate', finish_lock(process)))
    assert ready.read(6) == b'ready\n'


def assert_clean(base):
    assert not list(base.rglob('*.init.*')), 'an initialization directory was left behind'


def races(base):
    results = []
    for round_id in range(15):
        target = base / str(round_id)
        env = environment(target)
        with ThreadPoolExecutor(max_workers=4) as pool:
            futures = [pool.submit(locks, env, 'claim', '--job', f'j{i}', '--holder', 'worker', f'{i}.md') for i in range(4)]
            results.extend(f.result() for f in futures)
        current = locks(env, 'list')
        assert current.returncode == 0, current
        assert {json.loads(row)['job'] for row in current.stdout.splitlines()} == {'j0', 'j1', 'j2', 'j3'}, current
        assert locks(env, 'doctor').returncode == 0
        assert_clean(target)
    assert all(result.returncode == 0 and not result.stderr for result in results), results
    print('concurrent first use: 60/60 independent claims succeeded in 15 fresh stores')


def gated_init(base, fail=False, exit_early=False):
    env = environment(base)
    shim = base / 'shim'
    shim.mkdir()
    script = '''#!/usr/bin/python3
import os, subprocess, sys
from pathlib import Path
args = sys.argv[1:]
if 'init' not in args:
    os.execv(os.environ['REAL_GIT'], [os.environ['REAL_GIT'], *args])
if os.environ.get('INIT_EXIT_EARLY'):
    print('fatal: init racer exited before readiness', file=sys.stderr)
    sys.exit(128)
result = subprocess.run([os.environ['REAL_GIT'], *args])
Path(os.environ['CLAIM_READY']).write_text('ready\\n')
with Path(os.environ['CLAIM_GATE']).open('rb') as stream:
    stream.read(1)
if os.environ.get('INIT_FAIL'):
    print('fatal: injected initialization failure', file=sys.stderr)
    sys.exit(128)
sys.exit(result.returncode)
'''
    (shim / 'git').write_text(script)
    (shim / 'git').chmod(0o755)
    env.update(PATH=str(shim) + os.pathsep + env['PATH'], REAL_GIT=GIT,
               INIT_FAIL='1' if fail else '', INIT_EXIT_EARLY='1' if exit_early else '')
    with gated_claim(base, env, 'j', 'x.md') as (process, ready, release):
        await_ready(process, ready)
        assert not Path(env['GIT_LOCKS_STORE']).exists(), 'the store was exposed before git init completed'
        release.write(b'1')
        completed = finish_lock(process)
    if fail:
        assert completed.returncode == 2 and not completed.stdout, completed
        assert json.loads(completed.stderr)['reason'] == 'store-write'
        assert not Path(env['GIT_LOCKS_STORE']).exists(), 'a failed initialization exposed a usable store'
    else:
        assert completed.returncode == 0 and not completed.stderr, completed
        assert locks(env, 'doctor').returncode == 0
    assert_clean(base)


def early_exit(base):
    try:
        gated_init(base, exit_early=True)
    except AssertionError as error:
        detail = str(error)
        assert 'exited before gate' in detail and 'init racer exited before readiness' in detail, repr(detail)
    else:
        raise AssertionError('early init exit went undetected')


def occupied(base, kind):
    env = environment(base)
    target = Path(env['GIT_LOCKS_STORE'])
    if kind == 'file':
        target.write_text('preserve file\n')
    else:
        target.mkdir()
        if kind == 'nonempty':
            (target / 'keep').write_text('preserve directory\n')
        elif kind == 'fake':
            (target / 'HEAD').write_text('ref: refs/heads/main\n')
    before = {str(p.relative_to(base)): p.read_bytes() for p in base.rglob('*') if p.is_file()}
    result = locks(env, 'claim', '--job', 'j', '--holder', 'worker', 'x.md')
    assert result.returncode == 2 and not result.stdout, result
    assert json.loads(result.stderr)['reason'] == 'store-read'
    after = {str(p.relative_to(base)): p.read_bytes() for p in base.rglob('*') if p.is_file()}
    assert before == after, (before, after)
    assert_clean(base)


def parent_failure(base):
    env = environment(base)
    parent = base / 'readonly'
    parent.mkdir()
    env['GIT_LOCKS_STORE'] = str(parent / 'nested/store.git')
    try:
        parent.chmod(0o555)
        result = locks(env, 'claim', '--job', 'j', '--holder', 'worker', 'x.md')
        assert result.returncode == 2 and not result.stdout, result
        assert json.loads(result.stderr)['reason'] == 'store-write'
        assert not list(parent.iterdir())
    finally:
        parent.chmod(0o755)



def publish_race(base):
    env = environment(base)
    shim = base / 'shim'
    shim.mkdir()
    script = '''#!/usr/bin/python3
import os, sys
from pathlib import Path
Path(os.environ['CLAIM_READY']).write_text('ready\\n')
with Path(os.environ['CLAIM_GATE']).open('rb') as stream:
    stream.read(1)
os.execv(os.environ['REAL_MV'], [os.environ['REAL_MV'], *sys.argv[1:]])
'''
    (shim / 'mv').write_text(script)
    (shim / 'mv').chmod(0o755)
    env.update(PATH=str(shim) + os.pathsep + env['PATH'], REAL_MV=shutil.which('mv'))
    with ExitStack() as stack:
        racers = [stack.enter_context(gated_claim(base, env, f'j{i}', f'{i}.md')) for i in range(4)]
        for process, ready, _ in racers:
            await_ready(process, ready)
        for _, _, release in racers:
            release.write(b'1')
        results = [finish_lock(process) for process, _, _ in racers]
    assert all(result.returncode == 0 and not result.stderr for result in results), results
    assert len(locks(env, 'list').stdout.splitlines()) == 4
    assert_clean(base)


def no_templates(base):
    env = environment(base)
    template = base / 'template'
    template.mkdir()
    (template / 'foreign-data').write_text('this does not belong in the lock store')
    env['GIT_TEMPLATE_DIR'] = str(template)
    result = locks(env, 'claim', '--job', 'j', '--holder', 'worker', 'x.md')
    assert result.returncode == 0 and not result.stderr, result
    assert not (Path(env['GIT_LOCKS_STORE']) / 'foreign-data').exists()
    assert_clean(base)


def case(label, body):
    global checks
    try:
        with tempfile.TemporaryDirectory(prefix='locks-init-') as tmp:
            body(Path(tmp))
        checks += 1
    except Exception as error:  # noqa: BLE001 - report every case, then fail the suite
        detail = error.message if isinstance(error, jsonschema.ValidationError) else str(error)
        failures.append((label, detail))
        print(f'FAIL {label}: {detail}', flush=True)


case('concurrent initialization', races)
case('simultaneous directory publication', publish_race)
case('private preparation', gated_init)
case('early init exit reports racer output', early_exit)
case('failed private preparation', lambda base: gated_init(base, True))
for kind in ('empty', 'nonempty', 'fake', 'file'):
    case(f'occupied destination: {kind}', lambda base, k=kind: occupied(base, k))
case('unwritable parent', parent_failure)
case('foreign templates are excluded', no_templates)
print(f'store bootstrap: {checks} cases passed; {len(failures)} failed')
assert not failures, failures
