#!/usr/bin/env python3
"""Every suite of make test-container runs in exactly one CI shard, and lint-and-test fails unless all pass."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import re
import shutil
import tempfile
import textwrap

GUARD = 'node scripts/require-docker.mjs'
FLOOR = re.search(r"^FLOOR = '([^']+)'$", (ROOT / 'scripts/git-compatibility.py').read_text(), re.M).group(1)
# The lint-and-test step script, exactly: any edit, such as `|| true` after the test, could let a shard fail unseen.
GATE_SCRIPT = '''set -euo pipefail
printf 'suite results: %s\\n' "${RESULTS}"
[ -n "${RESULTS}" ]
for result in ${RESULTS}; do
  [ "${result}" = success ]
done'''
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


def suite_file(line):
    """The file one recipe line runs (python3 <file> ... or bash <file> ...), or None for any other line."""
    words = line.split()
    return words[1] if len(words) > 1 and words[0] in ('python3', 'bash') else None


def run_script(job_text):
    """The run: | block of a job's single step, dedented, or None when the job has no such block."""
    match = re.search(r'^        run: \|\n((?:          .*\n|\n)*)', job_text, re.M)
    return textwrap.dedent(match.group(1)).strip('\n') if match else None


def floor_targets(job_text):
    """The suite targets of the git-compatibility matrix entries for the floor release, in order."""
    entries = re.findall(r"^\s+- \{release: '([^']+)'(?:, target: ([\w-]+))?\}$", job_text, re.M)
    return [target for release, target in entries if release == FLOOR]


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
    # A suite runs once, whatever its arguments: the same file twice with different options is a duplicate too.
    runs = {}
    for shard in shards:
        for line in lines[shard]:
            file = suite_file(line)
            if file is None:
                errors.append(f'{line!r} in {shard} does not run a suite file as python3 <file> or bash <file>')
            else:
                runs.setdefault(file, []).append(shard)
    for file, owners in sorted(runs.items()):
        if len(owners) > 1:
            errors.append(f'{file} runs more than once: in {owners}')
    commands = ' '.join(union).split()
    for name in sorted(ELSEWHERE):
        if not (tests / name.removeprefix('test/')).is_file():
            errors.append(f'{name} is listed in ELSEWHERE but does not exist')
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
    if 'RESULTS: ${{ join(needs.*.result, \' \') }}' not in gate or run_script(gate) != GATE_SCRIPT:
        errors.append('lint-and-test does not require every needed result to be success')
    bash = job(text, 'bash-compatibility')
    if matrix(bash, 'shard') != shards:
        errors.append(f'the bash-compatibility matrix is not TEST_SHARDS: {matrix(bash, "shard")}')
    if '--suite-target "$SHARD"' not in bash or 'SHARD: ${{ matrix.shard }}' not in bash:
        errors.append('the bash-compatibility job does not run its shard through Bash 4.4')
    if 'name: bash-compatibility-${{ matrix.shard }}-receipts' not in bash:
        errors.append('the bash-compatibility job does not upload receipts under one artifact name per shard')
    interpreters = job(text, 'bash-interpreters')
    if ('--save-interpreters /work/artifacts/bash-interpreters' not in interpreters
            or 'name: bash-interpreters\n' not in interpreters
            or not re.search(r'^    needs: \[changes, bash-interpreters\]$', bash, re.M)
            or 'name: bash-interpreters\n' not in bash or '--interpreters bash-interpreters' not in bash
            or 'bash-compatibility.py fetch' in bash):
        errors.append('the bash-compatibility shards do not reuse the interpreters the bash-interpreters job builds once')
    git = job(text, 'git-compatibility')
    if floor_targets(git) != shards:
        errors.append(f'the git-compatibility floor entries are not TEST_SHARDS: {floor_targets(git)}')
    if '${TARGET:+--suite-target "$TARGET"}' not in git or 'TARGET: ${{ matrix.target }}' not in git:
        errors.append('the git-compatibility job does not run its floor shard')
    if 'name: git-compatibility-${{ matrix.release }}-${{ matrix.target || \'inventory\' }}-receipts' not in git:
        errors.append('the git-compatibility job does not upload receipts under one artifact name per entry')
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
    expect(check(twice, WORKFLOW, TESTS), 'test/capacity.py runs more than once')
    # The same suite file in two shards with different arguments is reported too, not only an identical line.
    varied = mutated(scratch, 'varied.mk', MAKEFILE, '\tbash test/test.sh\n', '\tbash test/test.sh\n\tpython3 test/capacity.py --again\n')
    expect(check(varied, WORKFLOW, TESTS), 'test/capacity.py runs more than once')
    # A recipe line that runs no suite file the check can name is reported.
    opaque = mutated(scratch, 'opaque.mk', MAKEFILE, '\tbash test/test.sh\n', '\tbash test/test.sh\n\tsh -c true\n')
    expect(check(opaque, WORKFLOW, TESTS), "'sh -c true' in test-shard-1 does not run a suite file")
    # A new test file that no shard runs is reported.
    tests = scratch / 'test'
    shutil.copytree(TESTS, tests)
    (tests / 'unassigned.py').write_text('')
    expect(check(MAKEFILE, WORKFLOW, tests), 'test/unassigned.py is in no shard')
    # An ELSEWHERE entry whose file is gone is reported.
    (tests / 'unicode-missing-locale.sh').unlink()
    expect(check(MAKEFILE, WORKFLOW, tests), 'test/unicode-missing-locale.sh is listed in ELSEWHERE but does not exist')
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
    # A gate that keeps the success test but ignores its status is reported: the step script must match exactly.
    ignored = mutated(scratch, 'ignored.yml', WORKFLOW, '[ "${result}" = success ]', '[ "${result}" = success ] || true')
    expect(check(MAKEFILE, ignored, TESTS), 'lint-and-test does not require every needed result to be success')
    # A bash-compatibility shard that builds its own interpreters again is reported.
    rebuilt = mutated(scratch, 'rebuilt.yml', WORKFLOW, ' --interpreters bash-interpreters', '')
    expect(check(MAKEFILE, rebuilt, TESTS), 'the bash-compatibility shards do not reuse the interpreters')
    # A floor shard the git-compatibility job does not run is reported.
    floorless = mutated(scratch, 'floorless.yml', WORKFLOW, f"          - {{release: '{FLOOR}', target: {shards[-1]}}}\n", '')
    expect(check(MAKEFILE, floorless, TESTS), 'the git-compatibility floor entries are not TEST_SHARDS')
    # A floor entry that runs the whole suite in one job again is reported.
    unsharded = mutated(scratch, 'unsharded.yml', WORKFLOW, f"          - {{release: '{FLOOR}', target: {shards[0]}}}\n",
                        f"          - {{release: '{FLOOR}'}}\n")
    expect(check(MAKEFILE, unsharded, TESTS), 'the git-compatibility floor entries are not TEST_SHARDS')
    # A git-compatibility job that drops the shard option, and so runs the whole suite in every floor entry, is reported.
    whole = mutated(scratch, 'whole.yml', WORKFLOW, ' ${TARGET:+--suite-target "$TARGET"}', '')
    expect(check(MAKEFILE, whole, TESTS), 'the git-compatibility job does not run its floor shard')
    # Floor entries that would upload receipts under one shared artifact name are reported.
    shared = mutated(scratch, 'shared.yml', WORKFLOW, "-${{ matrix.target || 'inventory' }}-receipts", '-receipts')
    expect(check(MAKEFILE, shared, TESTS), 'the git-compatibility job does not upload receipts under one artifact name per entry')

print(f'Test shards: {len(shards)} shards cover every suite exactly once; lint-and-test requires all of them')
