#!/usr/bin/env python3
"""Check that the Linux parity runner preserves the evidence for skipped and failing cells."""
import os
import runpy
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
runner = runpy.run_path(str(ROOT / 'scripts/linux-parity.py'))
fixture_outcome = runner['fixture_outcome']
shared_recipe = runner['shared_recipe']
input_contract = 'test/input-contract.py'
absent = '1 success fixtures are not available in this candidate yet: F-claim\n'

# Preserve aggregate evidence and give the same labels only to the split suites
# with family, slot and acquisition witnesses.
topics = runner['TOPICS']
expected_cli_topics = ['families', 'semaphore-slots', 'acquisition-identity']
for suite in ('test/test.sh', 'test/cli-suite-concurrency.sh', 'test/cli-suite-integrity.sh'):
    assert topics.get(suite) == expected_cli_topics, (suite, topics.get(suite))
for suite in ('test/cli-suite-claims.sh', 'test/cli-suite-smoke.sh'):
    assert topics.get(suite, []) == [], (suite, topics[suite])

store_failures = 'test/store-failures.py'
store_recipe = f'python3 {store_failures}'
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
            if self.readiness.read(1) != b'R':
                raise AssertionError('fixture exited before recording its child')
        raise subprocess.TimeoutExpired(self.args, deadline)


# If the fixture exits before publishing its PID, the pipe supplies EOF.
with FixtureProcess([sys.executable, '-c', 'pass']) as early_exit:
    try:
        early_exit.expire_after_readiness(runner['CELL_TIMEOUT'])
    except AssertionError as error:
        assert 'before recording its child' in str(error)
    else:
        raise AssertionError('accepted a fixture that never signalled readiness')

# A stopped cell must leave no owned process for the following cell to observe.
with tempfile.TemporaryDirectory() as tmp, subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()']) as sentinel:
    try:
        directory = Path(tmp)
        pid_file = directory / 'child.pid'
        fixture = directory / 'fixture.py'
        fixture.write_text(
            "import os, pathlib, subprocess, sys\n"
            "child = subprocess.Popen([sys.executable, '-c', 'import signal; signal.pause()'], start_new_session=True)\n"
            "pathlib.Path(sys.argv[1]).write_text(str(child.pid))\n"
            "with os.fdopen(int(os.environ['FIXTURE_READY_FD']), 'wb') as ready: ready.write(b'R')\n"
            "child.wait()\n"
        )
        row = {'implementation': 'bash', 'fixture': 'test/synthetic.py'}
        recipe = shlex.join([sys.executable, str(fixture), str(pid_file)])
        with patch.object(subprocess, 'Popen', FixtureProcess):
            runner['run_cell'](row, recipe, None, directory, [])
        assert row['outcome'] == 'failed' and 'runner bound' in row['reason'], row
        assert not Path('/proc', pid_file.read_text()).exists(), 'cell child still exists'
        assert sentinel.poll() is None, 'unrelated process was terminated'
    finally:
        sentinel.terminate()

print('parity reporting and fixture cleanup checks passed')
