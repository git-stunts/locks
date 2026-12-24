#!/usr/bin/env python3
"""Check that the Linux parity runner preserves the evidence for skipped and failing cells."""
import hashlib
import json
import os
import runpy
import select
import shlex
import subprocess
import sys
import tempfile
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import patch

import yaml

ROOT = Path(__file__).resolve().parents[1]
runner = runpy.run_path(str(ROOT / 'scripts/linux-parity.py'))
fixture_outcome = runner['fixture_outcome']
shared_recipe = runner['shared_recipe']
input_contract = 'test/input-contract.py'
absent = '1 success fixtures are not available in this candidate yet: F-claim\n'

# The install fixture exercises make install, which always stages the Bash binary.
assert 'test/install.py' in runner['REFERENCE_ONLY'], 'Bash install reported as shared CLI coverage'

# Preserve aggregate evidence and give the same labels only to the split suites
# with family, slot and acquisition witnesses.
topics = runner['TOPICS']
recipes = runpy.run_path(str(ROOT / 'scripts/test-tier.py'))['complete_tier']()
shared = runner['shared_recipes'](recipes)
for harness in ('test/release-verify.py', 'test/release-intent.py'):
    assert harness in recipes and harness not in shared, harness
assert 'test/release-guards.py' in shared  # invokes the selected CLI to release a lock

expected_cli_topics = ['families', 'semaphore-slots', 'acquisition-identity']
for suite in ('test/test.sh', 'test/cli-suite-concurrency.sh', 'test/cli-suite-integrity.sh'):
    assert topics.get(suite) == expected_cli_topics, (suite, topics.get(suite))
for suite in ('test/cli-suite-claims.sh', 'test/cli-suite-smoke.sh'):
    assert topics.get(suite, []) == [], (suite, topics[suite])

store_failures = 'test/store-failures.py'
store_recipe = f'python3 {store_failures}'
maintenance = 'test/store-maintenance.py'
maintenance_recipe = f'python3 {maintenance}'
assert shared_recipe(maintenance, maintenance_recipe, 'bash') == maintenance_recipe
assert shared_recipe(maintenance, maintenance_recipe, 'rust') == f'{maintenance_recipe} --rust-gc-wait'
assert shared_recipe(store_failures, store_recipe, 'bash') == store_recipe
assert shared_recipe(store_failures, store_recipe, 'rust') == f'{store_recipe} --retry-clock in-process'
for fixture in (input_contract, 'test/output-contract.py'):
    recipe = f'python3 {fixture}'
    for implementation in ('bash', 'rust'):
        assert shared_recipe(fixture, recipe, implementation) == f'{recipe} --shared'

assert fixture_outcome(input_contract, 'rust', 0, absent, ['D1']) == (
    'unrun', '1 preview fixtures unavailable: F-claim',
)
assert fixture_outcome(input_contract, 'rust', 2, absent, ['D1']) == ('failed', 'fixture command exited 2')
candidate_summary = '0 success fixtures are not available in this candidate yet: \n'
assert fixture_outcome(input_contract, 'rust', 0, candidate_summary, ['D1']) == ('passed', None)
kind, reason = fixture_outcome(input_contract, 'bash', 0, '312 passed; 0 failed\n', ['D1'])
assert kind == 'deliberate-difference' and 'D1' in reason and '#deliberate-differences-from-the-bash-reference' in reason
assert fixture_outcome('test/unicode-locale.sh', 'rust', 0, '4 passed, 0 failed, 1 skipped\n', []) == (
    'unrun', 'Unicode integration was skipped by the fixture',
)
assert fixture_outcome('test/unicode-locale.sh', 'bash', 0, '4 passed, 0 failed, 0 skipped\n', []) == ('passed', None)

configuration_outcome = runner['configuration_outcome']
root_case = {'witness': 'damaged root: cycle', 'configuration': {'case': 'root=symbolic-cycle'}}
assert configuration_outcome(root_case, 'PASS damaged root: cycle\n', 'failed') == ('passed', None)
assert configuration_outcome(root_case, 'FAIL damaged root: cycle broken\n', 'failed')[0] == 'failed'
assert configuration_outcome(root_case, 'PASS damaged root: cycle-extra\n', 'passed')[0] == 'failed'
assert configuration_outcome(root_case, '', 'failed')[0] == 'unrun'

for configuration in ('wrapper=failing-ps', 'wrapper=denied-ps'):
    wrapper_case = {'witness': 'distinct launch behavior', 'configuration': {'case': configuration}}
    kind, reason = configuration_outcome(wrapper_case, 'PASS distinct launch behavior\n', 'passed')
    assert kind == 'deliberate-difference'
    assert 'X46' in reason and '#terminal-ownership-when-ps-is-unavailable' in reason
    assert configuration_outcome(wrapper_case, 'FAIL distinct launch behavior\n', 'passed')[0] == 'failed'
    assert configuration_outcome(wrapper_case, 'PASS distinct launch behavior\n', 'failed')[0] == 'failed'
    assert configuration_outcome(wrapper_case, '', 'passed')[0] == 'failed'
d1_case = {'witness': 'usage-errors', 'configuration': {'case': 'difference=D1'}}
assert configuration_outcome(d1_case, 'PASS usage-errors\n', 'passed')[0] == 'deliberate-difference'

with tempfile.TemporaryDirectory() as scratch:
    inputs = Path(scratch)
    startup = runner['preview_startup'](Path('/bin/false'), inputs)
    assert startup['outcome'] == 'failed' and 'exited 1' in startup['reason']
    assert (inputs / startup['log']).is_file()
    assert runner['preview_startup'](None, inputs)['outcome'] == 'unrun'
    assert runner['build_metadata'](inputs, '1' * 40) is None
    binary = inputs / 'git-locks-preview'
    binary.write_bytes(b'test candidate')
    binary.chmod(0o700)
    (inputs / 'renewal.txt').write_text('test-only receipt\n')
    receipt = inputs / 'preview-build.json'
    runner['write_json'](receipt, {'source_commit': '2' * 40, 'sha256': runner['digest'](binary)})
    assert runner['build_metadata'](inputs, '2' * 40)['sha256'] == runner['digest'](binary)
    try:
        runner['build_metadata'](inputs, '1' * 40)
    except SystemExit as failure:
        assert 'does not match the source' in str(failure)
    else:
        raise AssertionError('accepted preview evidence from a different commit')

class FixtureProcess(subprocess.Popen):
    """Inject expiry only after this fixture's real child exists."""

    def __init__(self, *args, **kwargs):
        read_fd, write_fd = os.pipe()
        self.readiness = os.fdopen(read_fd, 'rb')
        try:
            env = dict(kwargs.pop('env', os.environ), FIXTURE_READY_FD=str(write_fd))
            super().__init__(*args, **kwargs, env=env, pass_fds=(write_fd,))
        except BaseException:
            self.readiness.close()
            raise
        finally:
            os.close(write_fd)

    def wait(self, *args, **kwargs):
        deadline = kwargs.get('timeout')
        if deadline is None:
            return super().wait(*args, **kwargs)
        self.expire_after_readiness(deadline)

    def expire_after_readiness(self, deadline):
        with self.readiness:
            if not select.select([self.readiness], [], [], deadline)[0]:
                raise AssertionError('fixture readiness watchdog expired')
            if self.readiness.read(1) != b'R':
                raise AssertionError('fixture exited before its child signalled readiness')
        raise subprocess.TimeoutExpired(self.args, deadline)


# A fixture that exits before signalling produces an immediate EOF.
with FixtureProcess([sys.executable, '-c', 'pass']) as early_exit:
    try:
        early_exit.expire_after_readiness(runner['CELL_TIMEOUT'])
    except AssertionError as error:
        assert 'before its child signalled readiness' in str(error)
    else:
        raise AssertionError('accepted a fixture that never signalled readiness')

# The child holds the only FIFO writer across its independent session.
with tempfile.TemporaryDirectory() as tmp, subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()']) as sentinel:
    try:
        directory = Path(tmp)
        lifetime = directory / 'child.fifo'
        os.mkfifo(lifetime)
        child = directory / 'child.py'
        child.write_text(
            "import os, signal, sys\n"
            "with open(sys.argv[1], 'wb') as lifetime:\n"
            "    if os.environ.get('FIXTURE_STALL'):\n"
            "        lifetime.write(b'W'); lifetime.flush()\n"
            "        signal.pause()\n"
            "    with os.fdopen(int(os.environ['FIXTURE_READY_FD']), 'wb') as ready: ready.write(b'R')\n"
            "    signal.pause()\n"
        )
        fixture = directory / 'fixture.py'
        fixture.write_text(
            "import os, subprocess, sys\n"
            "fd = int(os.environ['FIXTURE_READY_FD'])\n"
            "child = subprocess.Popen(sys.argv[1:], start_new_session=True, pass_fds=(fd,))\n"
            "os.close(fd)\n"
            "child.wait()\n"
        )
        row = {'implementation': 'bash', 'fixture': 'test/synthetic.py'}
        recipe = shlex.join([sys.executable, str(fixture), sys.executable, str(child), str(lifetime)])
        with os.fdopen(os.open(lifetime, os.O_RDONLY | os.O_NONBLOCK), 'rb', buffering=0) as reader:
            with patch.object(subprocess, 'Popen', FixtureProcess):
                runner['run_cell'](row, recipe, None, directory, [])
            assert row['outcome'] == 'failed' and 'runner bound' in row['reason'], row
            assert reader.read(1) == b'', 'fixture child still holds its FIFO writer'
        # A separate byte on the lifetime FIFO proves the stalled child owns it
        # before the injected watchdog reports that the readiness pipe timed out.
        with os.fdopen(os.open(lifetime, os.O_RDONLY | os.O_NONBLOCK), 'rb', buffering=0) as reader:
            real_select = select.select

            def stalled_after_open(*args):
                assert real_select([reader], [], [], runner['CELL_TIMEOUT'])[0], 'stalled child never opened its FIFO'
                assert reader.read(1) == b'W', 'missing detached child witness'
                return [], [], []

            diagnostic = directory / 'watchdog-error'
            with (patch.dict(os.environ, FIXTURE_STALL='1'), patch.object(subprocess, 'Popen', FixtureProcess),
                  patch.object(select, 'select', stalled_after_open), diagnostic.open('w') as output, redirect_stderr(output)):
                try:
                    runner['run_cell'](row, recipe, None, directory, [])
                except RuntimeError as error:
                    assert 'cell supervisor exited' in str(error)
                else:
                    raise AssertionError('accepted a stalled fixture')
            assert 'AssertionError: fixture readiness watchdog expired' in diagnostic.read_text()
            assert reader.read(1) == b'', 'stalled child still holds its FIFO writer'
        assert sentinel.poll() is None, 'unrelated process was terminated'
    finally:
        sentinel.terminate()


# Schedule evidence requires one exact result, even when a fixture exits successfully.
witness = 'publication boundary cleanup-cancel'
schedule_case = {'witness': witness, 'configuration': {'case': 'schedule=cancel-cleanup', 'schedule': 'cancel-cleanup'}}
assert configuration_outcome(schedule_case, f'PASS {witness}\n', 'passed') == ('passed', None)
assert configuration_outcome(schedule_case, f'PASS {witness}\nPASS {witness}\n', 'passed')[0] == 'failed'
assert configuration_outcome(schedule_case, f'FAIL wrapper ({witness}): cleanup incomplete\n', 'passed')[0] == 'failed'
assert configuration_outcome(schedule_case, f'PASS {witness}\n', 'failed')[0] == 'failed'
assert configuration_outcome(schedule_case, '', 'passed')[0] == 'failed'

with tempfile.TemporaryDirectory() as scratch:
    directory = Path(scratch)
    fixture = directory / 'witness.py'
    fixture.write_text(f'print({f"PASS {witness}"!r})\n')
    schedule = {**schedule_case, 'implementation': 'bash', 'fixture': str(fixture), 'attempts': []}
    report = directory / 'matrix.json'

    def checkpoint():
        runner['write_json'](report, {'schedules': [schedule]})

    runner['run_schedule'](schedule, (), None, directory, checkpoint, repeats=2)
    assert schedule['outcome'] == 'passed'
    assert [attempt['iteration'] for attempt in schedule['attempts']] == [1, 2]
    assert all((directory / attempt['log']).is_file() for attempt in schedule['attempts'])

    fixture.write_text(f'print({f"PASS {witness}"!r})\nraise SystemExit(1)\n')
    schedule['attempts'] = []
    runner['run_schedule'](schedule, (), None, directory, checkpoint, repeats=2)
    assert schedule['outcome'] == 'failed'
    assert len(schedule['attempts']) == 1
    assert schedule['attempts'][0]['exit_code'] == 1

    # The second invocation observes what was committed before it started.
    schedule.update(outcome='unrun', attempts=[])
    calls = []

    def interrupted(command, binary, log):
        if calls:
            retained = json.loads(report.read_text())['schedules'][0]
            assert [a['exit_code'] for a in retained['attempts']] == [0]
            raise KeyboardInterrupt
        calls.append(log)
        log.write_text(f'PASS {witness}\n')
        return 0

    with patch.dict(runner['run_schedule'].__globals__, run_fixture=interrupted):
        try:
            runner['run_schedule'](schedule, (), None, directory, checkpoint, repeats=2)
        except KeyboardInterrupt:
            pass
        else:
            raise AssertionError('interruption did not propagate')

    # A timeout ends the entire guarded worker run before any later schedule.
    rows = [{**schedule, 'outcome': 'unrun', 'attempts': []} for _ in range(2)]
    name = schedule['configuration']['schedule']
    body = {'schedules': rows}
    with patch.dict(runner['run_schedule'].__globals__, run_fixture=lambda *args: None,
                    SCHEDULES={name: (str(fixture), (), witness)}):
        runner['run_schedules'](body, None, False, directory, report)
    saved = json.loads(report.read_text())['schedules']
    assert saved[0]['outcome'] == 'failed' and saved[0]['attempts'][0]['exit_code'] is None
    assert saved[1]['outcome'] == 'unrun' and saved[1]['attempts'] == []

# A manual workflow retains the schedule artifacts without enabling repeats in ordinary CI.
workflow_path = ROOT / '.github/workflows/linux-parity.yml'
workflow = yaml.load(workflow_path.read_text(), Loader=yaml.BaseLoader)
manual = workflow['on'].get('workflow_dispatch') or {}
schedules = manual.get('inputs', {}).get('schedules') or {}
assert (schedules.get('type'), schedules.get('default')) == ('boolean', 'false'), 'missing explicit schedule opt-in'
assert not workflow['on']['workflow_call'], 'ordinary CI does not request schedule repetition'
parity = workflow['jobs']['parity']
assert any(step.get('env', {}).get('PARITY_SCHEDULES') == "${{ inputs.schedules && '1' || '0' }}"
           for step in parity['steps'])
calibration = workflow['jobs']['schedule-calibration']
assert calibration['if'] == "github.event_name == 'workflow_dispatch' && inputs.schedules"
assert any('test/calibration/schedule-calibration.py' in step.get('run', '') for step in calibration['steps'])
assert any(step.get('with', {}).get('name') == 'schedule-calibration' for step in calibration['steps'])


# Exercise both public Make entry points. Model the exporter's exclusive
# file creation in a temporary retained tree, without nesting a Docker worker.
def target_output(target, fixed, schedules=False):
    mode = f"PARITY_FIXED_OUTPUT={1 if fixed else ''}"
    commands = subprocess.check_output(['make', '-s', '-n', target, mode, f'PARITY_SCHEDULES={int(schedules)}'], cwd=ROOT, text=True)
    argv = shlex.split(next(line for line in commands.splitlines() if 'scripts/docker-run.py' in line))
    assert ('--schedules' in argv) == schedules, argv
    return Path(argv[argv.index('--output') + 1])


with tempfile.TemporaryDirectory() as scratch:
    retained = Path(scratch)
    for target, profile in [('parity-linux', 'worker'), ('parity-linux-floor', 'floor')]:
        for schedules_enabled in (False, True):
            assert target_output(target, fixed=True, schedules=schedules_enabled) == Path(f'/work/artifacts/parity-{profile}')
        snapshots = {}
        for attempt in (1, 2):
            destination = target_output(target, fixed=False)
            relative = destination.relative_to('/work/artifacts')
            assert relative.parts[0] == f'parity-{profile}', destination
            exported = retained / relative
            exported.mkdir(parents=True, exist_ok=True)
            payload = f'{profile} run {attempt}'.encode()
            with (exported / 'matrix.json').open('xb') as stream:
                stream.write(payload)
            checksum = hashlib.sha256(payload).hexdigest()
            with (exported / 'receipt.json').open('x') as stream:
                json.dump({'matrix.json': checksum}, stream)
            snapshots[exported] = checksum
        assert len(snapshots) == 2, snapshots
        for exported, expected in snapshots.items():
            assert hashlib.sha256((exported / 'matrix.json').read_bytes()).hexdigest() == expected
            assert json.loads((exported / 'receipt.json').read_text()) == {'matrix.json': expected}

print('parity reporting and consecutive evidence export checks passed')
