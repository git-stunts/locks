#!/usr/bin/env python3
"""Check that the Linux parity runner preserves the evidence for skipped and failing cells."""
import runpy
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
runner = runpy.run_path(str(ROOT / 'scripts/linux-parity.py'))
fixture_outcome = runner['fixture_outcome']
shared_recipe = runner['shared_recipe']
input_contract = 'test/input-contract.py'
absent = '1 success fixtures are not available in this candidate yet: F-claim\n'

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
assert kind == 'deliberate-difference' and 'D1' in reason and '/issues/169' in reason
assert fixture_outcome('test/unicode-locale.sh', 'rust', 0, '4 passed, 0 failed, 1 skipped\n', []) == (
    'unrun', 'Unicode integration was skipped by the fixture',
)
assert fixture_outcome('test/unicode-locale.sh', 'bash', 0, '4 passed, 0 failed, 0 skipped\n', []) == ('passed', None)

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

print('parity reporting checks passed')
