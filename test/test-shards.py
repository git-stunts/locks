#!/usr/bin/env python3
"""Every suite of make test-container runs in exactly one CI shard, and lint-and-test fails unless all pass."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import re
import shutil
import tempfile

GUARD = 'node scripts/require-docker.mjs'
# Top-level test entry points that are deliberately in no shard, and where each one runs instead.
ELSEWHERE = {
    'test/bash-compatibility.py': 'scripts/bash-compatibility.py (bash-compatibility job)',
    'test/bash-floor-suite.py': 'scripts/bash-compatibility.py --full (bash-compatibility job)',
    'test/bash-input-integrity.py': 'scripts/bash-compatibility.py (bash-compatibility job)',
    'test/candidate.py': 'a module the suites import',
    'test/child-setpgid-evidence.py': 'test/test.sh',
    'test/cooperating-workers.py': 'test/test.sh',
    'test/family-model.py': 'test/family-replacement.sh',
    'test/family-replacement.sh': 'sourced by test/test.sh',
    'test/git-compatibility.py': 'scripts/git-compatibility.py (git-compatibility job)',
    'test/store-fixture.py': 'a module the suites import',
    'test/test-shards.py': 'make lint-container',
    'test/unicode-missing-locale.sh': 'the unicode-without-en-us job',
}


def recipe(makefile, target):
    lines = subprocess.check_output(['make', '-f', str(makefile), '-s', '-n', target], cwd=ROOT, text=True).splitlines()
    return [line for line in lines if line != GUARD]


def job(workflow_text, name):
    """The text of one top-level job in the workflow, from its key to the next job's key."""
    match = re.search(rf'^  {re.escape(name)}:\n(.*?)(?=^  \S|\Z)', workflow_text, re.M | re.S)
    return match.group(1) if match else ''


def matrix(job_text, key):
    match = re.search(rf'^\s+{re.escape(key)}: \[([^\]]*)\]$', job_text, re.M)
    return [item.strip() for item in match.group(1).split(',')] if match else None


def check(makefile, workflow, tests):
    """Return every coverage and gate error for one Makefile, workflow and test directory."""
    errors = []
    declared = re.search(r'^TEST_SHARDS := (.+)$', makefile.read_text(), re.M)
    if not declared:
        return ['Makefile declares no TEST_SHARDS']
    shards = declared.group(1).split()
    lines = {shard: recipe(makefile, shard) for shard in shards}
    union = [line for shard in shards for line in lines[shard]]
    if recipe(makefile, 'test-container') != union:
        errors.append('test-container is not the union of TEST_SHARDS in order')
    for line in sorted(set(union)):
        owners = [shard for shard in shards if line in lines[shard]]
        count = sum(lines[shard].count(line) for shard in shards)
        if count > 1:
            errors.append(f'{line!r} is in more than one shard: {owners}')
    commands = ' '.join(union).split()
    for entry in sorted([*tests.glob('*.py'), *tests.glob('*.sh')]):
        name = f'test/{entry.name}'
        if name in ELSEWHERE:
            if name in commands:
                errors.append(f'{name} is listed as running elsewhere but is in a shard')
            continue
        if name not in commands:
            errors.append(f'{name} is in no shard')
    if 'python3 test/test-shards.py' not in recipe(makefile, 'lint-container'):
        errors.append('lint-container does not run test/test-shards.py')

    text = workflow.read_text()
    suite = job(text, 'suite')
    if matrix(suite, 'target') != ['lint-container', *shards]:
        errors.append(f'the suite job matrix is not lint-container plus TEST_SHARDS: {matrix(suite, "target")}')
    if 'python3 scripts/docker-run.py make "$TARGET"' not in suite or 'TARGET: ${{ matrix.target }}' not in suite:
        errors.append('the suite job does not run its matrix target through the guarded Docker runner')
    if 'name: test-docker-receipts-${{ matrix.target }}' not in suite:
        errors.append('the suite job does not upload receipts under one artifact name per target')
    gate = job(text, 'lint-and-test')
    if not re.search(r'^    needs: suite$', gate, re.M):
        errors.append('lint-and-test does not need the suite job')
    if not re.search(r'^    if: always\(\)$', gate, re.M):
        errors.append('lint-and-test does not run with if: always(), so a failed or cancelled shard could skip it')
    if 'RESULTS: ${{ join(needs.*.result, \' \') }}' not in gate or '[ "${result}" = success ]' not in gate:
        errors.append('lint-and-test does not require every needed result to be success')
    bash = job(text, 'bash-compatibility')
    if matrix(bash, 'shard') != shards:
        errors.append(f'the bash-compatibility matrix is not TEST_SHARDS: {matrix(bash, "shard")}')
    if '--suite-target "$SHARD"' not in bash or 'SHARD: ${{ matrix.shard }}' not in bash:
        errors.append('the bash-compatibility job does not run its shard through Bash 4.4')
    if 'name: bash-compatibility-${{ matrix.shard }}-receipts' not in bash:
        errors.append('the bash-compatibility job does not upload receipts under one artifact name per shard')
    return errors


def expect(errors, needle):
    assert any(needle in error for error in errors), (needle, errors)


def mutated(scratch, name, source, old, new, count=1):
    text = source.read_text()
    assert text.count(old) >= count, (source, old)
    target = scratch / name
    target.write_text(text.replace(old, new, count))
    return target


MAKEFILE = ROOT / 'Makefile'
WORKFLOW = ROOT / '.github/workflows/ci.yml'
TESTS = ROOT / 'test'

errors = check(MAKEFILE, WORKFLOW, TESTS)
assert errors == [], '\n'.join(errors)

with tempfile.TemporaryDirectory(prefix='git-locks-test-shards-') as tmp:
    scratch = Path(tmp)
    # A suite dropped from every shard is reported.
    dropped = mutated(scratch, 'dropped.mk', MAKEFILE, '\tpython3 test/capacity.py\n', '')
    expect(check(dropped, WORKFLOW, TESTS), 'test/capacity.py is in no shard')
    # A suite in two shards is reported (test.sh and capacity.py are in different shards).
    shards = re.search(r'^TEST_SHARDS := (.+)$', MAKEFILE.read_text(), re.M).group(1).split()
    twice = mutated(scratch, 'twice.mk', MAKEFILE, '\tbash test/test.sh\n', '\tbash test/test.sh\n\tpython3 test/capacity.py\n')
    expect(check(twice, WORKFLOW, TESTS), "'python3 test/capacity.py' is in more than one shard")
    # A new test file that no shard runs is reported.
    tests = scratch / 'test'
    shutil.copytree(TESTS, tests)
    (tests / 'unassigned.py').write_text('')
    expect(check(MAKEFILE, WORKFLOW, tests), 'test/unassigned.py is in no shard')
    # A shard the workflow does not run, in either job, is reported.
    unrun = mutated(scratch, 'unrun.yml', WORKFLOW, f', {shards[-1]}]', ']', count=2)
    unrun_errors = check(MAKEFILE, unrun, TESTS)
    expect(unrun_errors, 'the suite job matrix is not lint-container plus TEST_SHARDS')
    expect(unrun_errors, 'the bash-compatibility matrix is not TEST_SHARDS')
    # A gate that a cancelled or failed shard could skip or pass is reported.
    skippable = mutated(scratch, 'skippable.yml', WORKFLOW, '\n    needs: suite\n    if: always()\n', '\n    needs: suite\n')
    expect(check(MAKEFILE, skippable, TESTS), 'lint-and-test does not run with if: always()')
    lenient = mutated(scratch, 'lenient.yml', WORKFLOW, '[ "${result}" = success ]', '[ "${result}" != failure ]')
    expect(check(MAKEFILE, lenient, TESTS), 'lint-and-test does not require every needed result to be success')

print(f'Test shards: {len(shards)} shards cover every suite exactly once; lint-and-test requires all of them')
