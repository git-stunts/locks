#!/usr/bin/env python3
"""Every suite of make test-container runs in exactly one CI shard, and lint-and-test fails unless all pass.

The complete tier is make test-container (every shard). The fast tier (make check-fast) is FAST_TIER,
a subset of the complete tier's suites that no CI job and no git hook runs; the hooks run on the host
without Docker. Test entry points carry an executable bit exactly when they start with a shebang."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import importlib.util
import os
import re
import shutil
import tempfile
import textwrap
import tomllib
from unittest.mock import patch

import yaml

# The verifier and the runner must identify the same suite for a recipe line.
tier_spec = importlib.util.spec_from_file_location('test_tier', ROOT / 'scripts/test-tier.py')
tier = importlib.util.module_from_spec(tier_spec)
tier_spec.loader.exec_module(tier)

GUARD = 'node scripts/require-docker.mjs'
FLOOR = re.search(r"^FLOOR = '([^']+)'$", (ROOT / 'scripts/git-compatibility.py').read_text(), re.MULTILINE).group(1)
# The lint-and-test step script, exactly: any edit, such as `|| true` after the test, could let a shard fail unseen.
GATE_SCRIPT = '''set -euo pipefail
printf 'suite: %s\\nLinux parity: %s\\n' "$SUITE_RESULT" "$PARITY_RESULT"
[ "$SUITE_RESULT" = success ]
if [ "$EVENT" = workflow_dispatch ]; then
  [ "$PARITY_RESULT" = skipped ]
else
  [ "$PARITY_RESULT" = success ]
fi'''
GATE_ENV = (
    '        env:\n'
    '          EVENT: ${{ github.event_name }}\n'
    '          SUITE_RESULT: ${{ needs.suite.result }}\n'
    '          PARITY_RESULT: ${{ needs.linux-parity.result }}\n'
)
GATE_HEADER = '  lint-and-test:'
GATE_NEEDS = '    needs: [suite, linux-parity]'
GATE_ALWAYS = '    if: always()'
GATE_STEP = '      - name: Require the Docker suites and Linux parity to have succeeded'
# Pin the entire job. A valid shell gate does nothing if Actions skips the step
# or treats its failure as success, so checking just the shell is insufficient.
GATE_JOB = (
    f'{GATE_NEEDS}\n'
    f'{GATE_ALWAYS}\n'
    '    runs-on: ubuntu-latest\n'
    '    steps:\n'
    f'{GATE_STEP}\n'
    f'{GATE_ENV}'
    '        run: |\n'
    f'{textwrap.indent(GATE_SCRIPT, " " * 10)}'
)
GATE_ERROR = 'lint-and-test differs from the required job and step'
PARITY_CALL = '    uses: ./.github/workflows/linux-parity.yml'
PARITY_CONDITION = "    if: github.event_name != 'workflow_dispatch'"
# The Python lint, exactly, after its Docker guard: ruff must be on PATH (the toolchain image pins it), or the
# target fails naming ruff; it never skips, never ignores a finding and never runs on the host.
LINT_PYTHON = [
    ("command -v ruff >/dev/null || { echo 'lint-python: ruff is not on PATH; the guarded toolchain image"
     " (scripts/docker/Dockerfile) pins it. The Python lint never skips and never runs on the host.' >&2; exit 1; }"),
    'ruff check --no-cache --quiet',
]
# Top-level test entry points that are deliberately in no shard, and where each one runs instead.
ELSEWHERE = {
    'test/bash-compatibility.py': 'scripts/bash-compatibility.py (bash-compatibility job)',
    'test/bash-floor-suite.py': 'scripts/bash-compatibility.py --full (bash-compatibility job)',
    'test/bash-input-integrity.py': 'scripts/bash-compatibility.py (bash-compatibility job)',
    'test/candidate.py': 'a module the suites import',
    'test/fixture_session.py': 'PTY session cleanup imported by the wrapper lifecycle suite',
    'test/candidate.sh': 'a module the Bash suites source',
    'test/child-setpgid-evidence.py': 'test/cli-suite-integrity.sh',
    'test/cli-harness.sh': 'shared setup sourced by the Bash CLI suites',
    'test/cooperating-workers.py': 'test/cli-suite-integrity.sh',
    'test/doctor_diagnostic.py': 'shared assertions for doctor-findings.py and the Rust preview_doctor suite',
    'test/family-model.py': 'test/family-replacement.sh',
    'test/family-replacement.sh': 'sourced by test/cli-suite-integrity.sh',
    'test/git-compatibility.py': 'scripts/git-compatibility.py (git-compatibility job)',
    'test/publication-guard-artifact.py': 'make rust-container (rust-core job)',
    'test/store-fixture.py': 'a module the suites import',
    'test/test-shards.py': 'make lint-container',
    'test/test.sh': 'aggregate Linux parity entry',
    'test/unicode-missing-locale.sh': 'the unicode-without-en-us job',
}


def recipe(makefile, target):
    lines = subprocess.check_output(['make', '-f', str(makefile), '-s', '-n', target], cwd=ROOT, text=True).splitlines()
    return [line for line in lines if line != GUARD]


def python_lint(makefile):
    """Return an error unless lint-python is exactly the guarded ruff check and lint-container runs it first."""
    done = subprocess.run(['make', '-f', str(makefile), '-s', '-n', 'lint-python'], cwd=ROOT, text=True,
                          capture_output=True, check=False)
    if done.returncode or done.stdout.splitlines() != [GUARD, *LINT_PYTHON]:
        return ['lint-python is not the Docker guard followed by the guarded ruff check']
    if recipe(makefile, 'lint-container')[:len(LINT_PYTHON)] != LINT_PYTHON:
        return ['lint-container does not run lint-python first']
    return []


def job(workflow_text, name):
    """The text of one top-level job in the workflow, from its key to the next job's key."""
    match = re.search(rf'^  {re.escape(name)}:\n(.*?)(?=^  \S|\Z)', workflow_text, re.MULTILINE | re.DOTALL)
    return match.group(1) if match else ''


def matrix(job_text, key):
    match = re.search(rf'^\s+{re.escape(key)}: \[([^\]]*)\]$', job_text, re.MULTILINE)
    return [item.strip() for item in match.group(1).split(',')] if match else None


suite_file = tier.suite_file


def floor_targets(job_text):
    """Read the floor release's matrix rows as YAML values in declared order."""
    strategy = mapping(job_yaml(job_text).get('strategy'))
    entries = mapping(strategy.get('matrix')).get('include')
    if not isinstance(entries, list):
        return []
    return [
        entry.get('target') for entry in entries
        if isinstance(entry, dict) and entry.get('release') == FLOOR
    ]


def mapping(value):
    return value if isinstance(value, dict) else {}


def job_yaml(job_text):
    try:
        return mapping(yaml.safe_load(job_text))
    except yaml.YAMLError:
        return {}


def steps(job_text):
    defined = job_yaml(job_text).get('steps')
    return [step for step in defined if isinstance(step, dict)] if isinstance(defined, list) else []


def has_run_binding(job_steps, command, variable):
    return any(
        isinstance(step.get('run'), str) and step['run'].strip() == command
        and mapping(step.get('env')).get(variable[0]) == variable[1]
        for step in job_steps
    )


def has_upload_name(job_steps, name):
    return any(
        isinstance(step.get('uses'), str) and step['uses'].startswith('actions/upload-artifact@')
        and mapping(step.get('with')).get('name') == name
        for step in job_steps
    )


# Require the host steps and their control flow in order. Comments and blank
# lines stay outside the policy, as does the wording of the literal advice.
HOOK_SETUP = (
    'set -euo pipefail',
    'hooks="$(cd "${BASH_SOURCE[0]%/*}" && pwd)"',
    'unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_PREFIX',
    'top="$(git rev-parse --show-toplevel)"',
    'cd "${top}"',
)
HOST_LINT = 'bash "${hooks}/lint-host.sh"'
HOOK_STATEMENTS = {
    'lint-versions.sh': ('export required_shellcheck=0.9.0 required_shfmt=3.6.0',),
    'pre-commit': (*HOOK_SETUP, HOST_LINT, 'python3 scripts/lint-test-clocks.py'),
    'pre-push': (*HOOK_SETUP, HOST_LINT, 'python3 scripts/roadmap.py --check'),
    'lint-host.sh': (
        'set -euo pipefail',
        'unset SHELLCHECK_OPTS',
        'source "$(dirname "${BASH_SOURCE[0]}")/lint-versions.sh"',
        "sc_version=$(shellcheck --version | sed -n 's/^version: //p')",
        'fmt_version=$(shfmt --version)',
        'if [[ ${sc_version} != "${required_shellcheck}" || ${fmt_version#v} != "${required_shfmt}" ]]; then',
        'printf \'lint-host: require ShellCheck %s and shfmt %s, found ShellCheck %s and shfmt %s\\n\' "${required_shellcheck}" "${required_shfmt}" "${sc_version:-unknown}" "${fmt_version:-unknown}" >&2',
        'exit 1',
        'fi',
        'list=$(sed -n \'s/^SCRIPTS := //p\' Makefile)',
        'read -r -a scripts <<<"${list}"',
        '((${#scripts[@]})) || {',
        "echo 'lint-host: no SCRIPTS list in Makefile' >&2",
        'exit 1',
        '}',
        'shellcheck --norc -S style -o all "${scripts[@]}"',
        'shfmt -d -i 2 -ci -bn "${scripts[@]}"',
    ),
}
NEXT_STEP = re.compile(r"echo '[^']*make check-fast[^']*'")


def hook_errors(hooks):
    """Check the hook inventory and supported host statements without running shell text."""
    errors = []
    for hook in sorted(hooks.iterdir()):
        if hook.name not in HOOK_STATEMENTS or hook.is_symlink() or not hook.is_file():
            errors.append(f'scripts/hooks/{hook.name} is not a supported host hook file')
    for name, required in HOOK_STATEMENTS.items():
        hook = hooks / name
        if not hook.exists():
            if not hook.is_symlink():
                errors.append(f'scripts/hooks/{name} is missing')
            continue
        if hook.is_symlink() or not hook.is_file():
            continue
        with hook.open(encoding='utf-8', newline='') as stream:
            source = stream.read()
        if '\r' in source:
            errors.append(f'scripts/hooks/{name} must use LF newlines')
            continue
        lines = source.split('\n')
        if lines[0] != '#!/usr/bin/env bash':
            errors.append(f'scripts/hooks/{name} does not start with the supported Bash shebang')
        statements = [line for raw in lines[1:] if (line := raw.strip(' \t')) and not line.startswith('#')]
        approved = []
        notices = 0
        for statement in statements:
            if statement in required:
                approved.append(statement)
            elif name == 'pre-push' and NEXT_STEP.fullmatch(statement):
                notices += 1
            else:
                errors.append(f'scripts/hooks/{name} has an unsupported host hook statement: {statement!r}')
        if tuple(approved) != required:
            errors.append(f'scripts/hooks/{name} does not run the supported host statements in order exactly once')
        if name == 'pre-push' and (notices != 1 or not NEXT_STEP.fullmatch(statements[-1])):
            errors.append('the pre-push hook must contain exactly one final echo naming make check-fast')
    return errors


def fast_tier(makefile, workflow, hooks, complete):
    """Return every error in the fast tier: its suites, its targets, and its absence from CI and the git hooks."""
    errors = []
    declared = re.search(r'^FAST_TIER := (.+)$', makefile.read_text(), re.MULTILINE)
    if not declared:
        return ['Makefile declares no FAST_TIER']
    suites = declared.group(1).split()
    for name in sorted({name for name in suites if suites.count(name) > 1}):
        errors.append(f'{name} is in the fast tier more than once')
    for name in suites:
        if name not in complete:
            errors.append(f'{name} is in the fast tier but not in the complete tier (test-container)')
    if recipe(makefile, 'check-fast') != ['python3 scripts/check-fast.py']:
        errors.append('check-fast does not run scripts/check-fast.py')
    if recipe(makefile, 'push-verified')[:1] != ['python3 scripts/check-fast.py --require-commit']:
        errors.append('push-verified does not run the fast tier for a clean commit before it pushes')
    runner = CHECK_FAST.read_text()
    if ("COMMAND = ['make', 'check-fast-container']\n" not in runner
            or "[sys.executable, 'scripts/docker-run.py', *COMMAND]" not in runner):
        errors.append('scripts/check-fast.py does not run check-fast-container through the guarded Docker runner')
    if recipe(makefile, 'check-fast-container') != ['python3 scripts/test-tier.py ' + ' '.join(suites)]:
        errors.append('check-fast-container does not run exactly FAST_TIER through scripts/test-tier.py')
    errors.extend(hook_errors(hooks))
    # Only the complete tier gates a merge: no CI job, required or not, runs the fast tier.
    for needle in ('check-fast', 'FAST_TIER', 'test-tier.py'):
        if needle in workflow.read_text():
            errors.append(f'the workflow mentions {needle}: the fast tier must not be wired to CI')
    return errors


def modes(root):
    """Return an error for each test or script entry point whose executable bit disagrees with its shebang."""
    errors = []
    for directory in ('test', 'scripts'):
        for entry in sorted((root / directory).rglob('*')):
            relative = entry.relative_to(root)
            if relative.parts[:2] == ('scripts', 'vendor') or entry.suffix not in ('.py', '.sh') or not entry.is_file():
                continue
            with entry.open('rb') as stream:
                shebang = stream.read(2) == b'#!'
            executable = bool(entry.stat().st_mode & 0o111)
            if shebang and not executable:
                errors.append(f'{relative} starts with #! but is not executable')
            elif executable and not shebang:
                errors.append(f'{relative} is executable but does not start with #!')
    return errors


def check(makefile, workflow, tests, hooks=None):
    """Return every coverage and gate error for one Makefile, workflow, test directory and hook directory."""
    errors = []
    declared = re.search(r'^TEST_SHARDS := (.+)$', makefile.read_text(), re.MULTILINE)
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
    for name in sorted(ELSEWHERE):
        if not (tests / name.removeprefix('test/')).is_file():
            errors.append(f'{name} is listed in ELSEWHERE but does not exist')
    for entry in sorted([*tests.glob('*.py'), *tests.glob('*.sh')]):
        name = f'test/{entry.name}'
        if name in ELSEWHERE:
            if name in runs:
                errors.append(f'{name} is listed as running elsewhere but is in a shard')
            continue
        if name not in runs:
            errors.append(f'{name} is in no shard')
    errors.extend(fast_tier(makefile, workflow, hooks or HOOKS, set(runs)))
    if 'bash scripts/hooks/lint-host.sh' not in recipe(makefile, 'lint-container'):
        errors.append('lint-container does not run the version-checked shell lint')
    if 'python3 test/test-shards.py' not in recipe(makefile, 'lint-container'):
        errors.append('lint-container does not run test/test-shards.py')
    errors.extend(python_lint(makefile))

    text = workflow.read_text()
    suite = job(text, 'suite')
    if matrix(suite, 'target') != ['lint-container', *shards]:
        errors.append(f'the suite job matrix is not lint-container plus TEST_SHARDS: {matrix(suite, "target")}')
    suite_steps = steps(suite)
    if not has_run_binding(suite_steps, 'python3 scripts/docker-run.py make "$TARGET"',
                           ('TARGET', '${{ matrix.target }}')):
        errors.append('the suite job does not run its matrix target through the guarded Docker runner')
    if not has_upload_name(suite_steps, 'test-docker-receipts-${{ matrix.target }}'):
        errors.append('the suite job does not upload receipts under one artifact name per target')
    parity = job(text, 'linux-parity')
    if PARITY_CALL not in parity.splitlines() or PARITY_CONDITION not in parity.splitlines():
        errors.append('complete CI does not call Linux parity except on staging dispatches')
    gate = job(text, 'lint-and-test').rstrip('\n')
    if text.splitlines().count(GATE_HEADER) != 1 or gate != GATE_JOB:
        errors.append(GATE_ERROR)
    bash = job(text, 'bash-compatibility')
    if matrix(bash, 'shard') != shards:
        errors.append(f'the bash-compatibility matrix is not TEST_SHARDS: {matrix(bash, "shard")}')
    bash_steps = steps(bash)
    bash_command = ('python3 scripts/docker-run.py python3 scripts/bash-compatibility.py test '
                    '--interpreters bash-interpreters --full --suite-target "$SHARD"')
    if not has_run_binding(bash_steps, bash_command, ('SHARD', '${{ matrix.shard }}')):
        errors.append('the bash-compatibility job does not run its shard through Bash 4.4')
    if not has_upload_name(bash_steps, 'bash-compatibility-${{ matrix.shard }}-receipts'):
        errors.append('the bash-compatibility job does not upload receipts under one artifact name per shard')
    interpreters = job(text, 'bash-interpreters')
    if ('--save-interpreters /work/artifacts/bash-interpreters' not in interpreters
            or 'name: bash-interpreters\n' not in interpreters
            or not re.search(r'^    needs: \[changes, bash-interpreters\]$', bash, re.MULTILINE)
            or 'name: bash-interpreters\n' not in bash or '--interpreters bash-interpreters' not in bash
            or 'bash-compatibility.py fetch' in bash):
        errors.append('the bash-compatibility shards do not reuse the interpreters the bash-interpreters job builds once')
    git = job(text, 'git-compatibility')
    if floor_targets(git) != shards:
        errors.append(f'the git-compatibility floor entries are not TEST_SHARDS: {floor_targets(git)}')
    floor_command = ('python3 scripts/docker-run.py python3 scripts/git-compatibility.py test '
                     '--release "$RELEASE" ${TARGET:+--suite-target "$TARGET"}')
    if not has_run_binding(steps(git), floor_command, ('TARGET', '${{ matrix.target }}')):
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
HOOKS = ROOT / 'scripts/hooks'
CHECK_FAST = ROOT / 'scripts/check-fast.py'

def ruff_policy_errors(source):
    """Check explicit ignores, path exclusions, and overrides of default rule or file selection."""
    config = tomllib.loads(source)
    comments = []
    # In valid TOML, a hash is either inside a string or starts a comment.
    # Inserting text after it changes the parsed value only in the former case.
    for line in re.finditer(r'[^\n]+', source):
        for mark in re.finditer('#', line.group()):
            offset = line.start() + mark.end()
            try:
                marked = tomllib.loads(source[:offset] + 'marker' + source[offset:])
            except tomllib.TOMLDecodeError:
                # Changing a quoted key can create a duplicate. Changing comment text cannot.
                continue
            if marked == config:
                comments.append(line.group()[mark.end():].strip())
                break

    required = {}
    def require(subject, setting):
        required.setdefault(subject, set()).add(setting)

    for key in ('include', 'extend', 'select'):
        if key in config:
            require(key, key)
    if 'select' in config.get('lint', {}):
        require('lint.select', 'lint.select')
    for prefix, settings in (('', config), ('lint.', config.get('lint', {}))):
        for key in ('ignore', 'extend-ignore', 'exclude', 'extend-exclude'):
            for value in settings.get(key, []):
                require(value, prefix + key)
        for key in ('per-file-ignores', 'extend-per-file-ignores'):
            for pattern, rules in settings.get(key, {}).items():
                for rule in rules:
                    require(f'{pattern} {rule}', prefix + key)
    labels = {}
    preferred = {}
    for subject, settings in required.items():
        for setting in settings:
            entry = (setting, subject)
            label = f'[{setting}] {subject}'
            labels[label] = entry
            preferred[entry] = label
    for subject, settings in required.items():
        if len(settings) == 1 and subject not in labels:
            entry = (next(iter(settings)), subject)
            labels[subject] = entry
            preferred[entry] = subject

    # A path can contain the delimiter. Credit only the longest matching label.
    unexplained = set(preferred)
    ordered = sorted(labels, key=len, reverse=True)
    for comment in comments:
        for label in ordered:
            prefix = label + ': '
            if comment.startswith(prefix) and comment[len(prefix):].strip():
                unexplained.discard(labels[label])
                break
    return [f'ruff.toml needs a comment: # {label}: reason'
            for label in sorted(preferred[entry] for entry in unexplained)]


def cli_suite_errors(aggregate, complete):
    """The aggregate parity entry and complete tier run the same named CLI suites."""
    delegates = re.findall(r'^source "\$\{HERE\}/(cli-suite-[a-z-]+\.sh)"$', aggregate, re.MULTILINE)
    if not delegates:
        return ['test/test.sh does not delegate to any CLI suites']
    registered = [
        path.removeprefix('test/') for line in complete if (path := suite_file(line))
        and path.startswith('test/cli-suite-')
    ]
    errors = []
    calls = re.findall(r'^run_cli_suite_([a-z]+)$', aggregate, re.MULTILINE)
    if (
        len(delegates) != len(set(delegates))
        or sorted(delegates) != sorted(registered)
        or delegates != [f'cli-suite-{name}.sh' for name in calls]
    ):
        errors.append('parity and the complete tier must each run every CLI suite once')
    if any(suite_file(line) == 'test/test.sh' for line in complete):
        errors.append('test/test.sh is a parity entry and must not duplicate the sharded CLI cases')
    return errors


cli_aggregate = (TESTS / 'test.sh').read_text()
complete = recipe(MAKEFILE, 'test-container')
errors = check(MAKEFILE, WORKFLOW, TESTS) + modes(ROOT) + cli_suite_errors(cli_aggregate, complete)
errors += ruff_policy_errors((ROOT / 'ruff.toml').read_text())
assert errors == [], '\n'.join(errors)

with tempfile.TemporaryDirectory(prefix='git-locks-test-shards-') as tmp:
    scratch = Path(tmp)
    # An explanation for one entry must not excuse any other rule or path.
    policy = 'exclude = ["scripts/vendor"] # scripts/vendor: Third-party fixtures are tested separately\n'
    for sample, unexplained in (
            (policy.replace('"scripts/vendor"', '"scripts/vendor", "crates"'), 'crates'),
            (policy + '\n[lint]\nignore = ["F401", "F841"] # F401: fixture imports register cases\n', 'F841'),
            (policy + '\n[lint.per-file-ignores]\n"test/*.py" = ["E402"]\n', 'E402')):
        expect(ruff_policy_errors(sample), unexplained)
    for subject, setting in (
            ('lint.select', '[lint]\nselect = ["E9"]'),
            ('include', 'include = ["scripts/example.py"]'),
            ('extend', 'extend = "other.toml"')):
        changed = policy + '\n' + setting + '\n'
        expect(ruff_policy_errors(changed), subject)
        assert not ruff_policy_errors(changed + f'# {subject}: Coverage is maintained by the shared policy\n')
    assert not ruff_policy_errors(policy)
    indented = 'line-length = 88\n  force-exclude = true\n exclude = ["third#party"] # third#party: vendored files\n'
    assert not ruff_policy_errors(indented)
    expect(ruff_policy_errors(indented.split(' # ')[0]), 'third#party')
    colon_paths = 'exclude = ["generated", "generated: snapshots"] # generated: snapshots: test data\n'
    assert len(ruff_policy_errors(colon_paths)) == 1
    assert not ruff_policy_errors(colon_paths + '# generated: build outputs\n')
    hash_keys = ('[lint.per-file-ignores]\n'
                 '"#.py" = ["F401"] # #.py F401: fixture imports\n'
                 '"#marker.py" = ["E402"] # #marker.py E402: fixture setup\n')
    assert not ruff_policy_errors(hash_keys)
    collision = 'exclude = ["F401"] # F401: generated fixture path\n[lint]\nignore = ["F401"]\n'
    expect(ruff_policy_errors(collision), '[lint.ignore] F401')
    qualified = collision.replace('# F401:', '# [exclude] F401:')
    assert len(ruff_policy_errors(qualified)) == 1
    assert not ruff_policy_errors(qualified + '# [lint.ignore] F401: imports register fixtures\n')
    literal = qualified.replace('exclude = ["F401"]', 'exclude = ["F401", "[exclude] F401"]')
    literal += '# [lint.ignore] F401: fixture imports\n'
    assert ruff_policy_errors(literal) == ['ruff.toml needs a comment: # [exclude] [exclude] F401: reason']
    assert not ruff_policy_errors(literal + '# [exclude] [exclude] F401: generated directory\n')
    scoped = policy + '\n[lint.per-file-ignores]\n"test/*.py" = ["E402"] # test/*.py E402: Guard runs before test imports\n'
    assert not ruff_policy_errors(scoped)
    expect(ruff_policy_errors(scoped.replace('"test/*.py"', '"*.py"')), '*.py E402')
    assert not ruff_policy_errors(policy + '\n[lint]\nignore = ["F401"] # F401: fixture imports register cases\n')
    host_only = mutated(scratch, 'host-only.mk', MAKEFILE, '\n\tbash scripts/hooks/lint-host.sh\n\tpython3 test/test-shards.py', '\n\tpython3 test/test-shards.py')
    expect(check(host_only, WORKFLOW, TESTS), 'lint-container does not run the version-checked shell lint')

    # A different ShellCheck or shfmt can accept files that fail in the guarded worker.
    for tool, label, required in [('shellcheck', 'ShellCheck', '0.9.0'), ('shfmt', 'shfmt', '3.6.0')]:
        case = scratch / f'mismatched-{tool}'
        case.mkdir()
        (case / 'Makefile').write_text('SCRIPTS := clean.sh\n')
        (case / 'clean.sh').write_text('#!/bin/sh\nexit 0\n')
        shim = case / tool
        version_line = 'version: 99.0' if tool == 'shellcheck' else 'v99.0'
        shim.write_text(f'#!/bin/sh\nif [ "$1" = --version ]; then echo "{version_line}"; else exit 0; fi\n')
        shim.chmod(0o755)
        env = dict(os.environ, PATH=f"{case}:{os.environ['PATH']}")
        result = subprocess.run(['bash', str(HOOKS / 'lint-host.sh')], cwd=case, env=env,
                                capture_output=True, text=True, check=False)
        assert result.returncode and label in result.stderr and required in result.stderr and '99.0' in result.stderr, result

    # PR #247's argument check must produce SC2015 even when a developer's
    # environment or personal ShellCheck configuration suppresses that rule.
    sample = scratch / 'shellcheck-parity'
    sample.mkdir()
    (sample / 'Makefile').write_text('SCRIPTS := sample.sh\n')
    (sample / 'sample.sh').write_text('#!/usr/bin/env bash\nfail() { exit 2; }\n'
                                      '(($# > 1)) && [[ -n "$2" ]] || fail "missing directory" 2\n')
    config = sample / 'config'
    config.mkdir()
    (config / 'shellcheckrc').write_text('disable=SC2015\n')
    missed = []
    for name, overrides in [('default', {}), ('options', {'SHELLCHECK_OPTS': '--exclude=SC2015'}),
                            ('rc', {'XDG_CONFIG_HOME': str(config)})]:
        result = subprocess.run(['bash', str(HOOKS / 'lint-host.sh')], cwd=sample,
                                env=dict(os.environ, **overrides), capture_output=True, text=True, check=False)
        if not result.returncode or 'SC2015' not in result.stdout:
            missed.append(name)
    assert not missed, f'host shell lint missed SC2015 with {missed}'

    # A suite dropped from every shard is reported.
    dropped = mutated(scratch, 'dropped.mk', MAKEFILE, '\tpython3 test/capacity.py\n', '')
    expect(check(dropped, WORKFLOW, TESTS), 'test/capacity.py is in no shard')
    # A suite in two shards is reported (the CLI smoke and capacity suites are in different shards).
    shards = re.search(r'^TEST_SHARDS := (.+)$', MAKEFILE.read_text(), re.MULTILINE).group(1).split()
    twice = mutated(scratch, 'twice.mk', MAKEFILE, '\tbash test/cli-suite-smoke.sh\n', '\tbash test/cli-suite-smoke.sh\n\tpython3 test/capacity.py\n')
    expect(check(twice, WORKFLOW, TESTS), 'test/capacity.py runs more than once')
    # The same suite file in two shards with different arguments is reported too, not only an identical line.
    varied = mutated(scratch, 'varied.mk', MAKEFILE, '\tbash test/cli-suite-smoke.sh\n', '\tbash test/cli-suite-smoke.sh\n\tpython3 test/capacity.py --again\n')
    expect(check(varied, WORKFLOW, TESTS), 'test/capacity.py runs more than once')
    # A recipe line that runs no suite file the check can name is reported.
    opaque = mutated(scratch, 'opaque.mk', MAKEFILE, '\tbash test/cli-suite-smoke.sh\n', '\tbash test/cli-suite-smoke.sh\n\tsh -c true\n')
    expect(check(opaque, WORKFLOW, TESTS), "'sh -c true' in test-shard-1 does not run a suite file")
    # A sourced fixture that the parity entry never calls is reported.
    omitted_delegate = cli_aggregate.replace('run_cli_suite_smoke\n', '')
    assert omitted_delegate != cli_aggregate
    assert cli_suite_errors(omitted_delegate, complete) == [
        'parity and the complete tier must each run every CLI suite once',
    ]
    # Calling the old aggregate in the complete tier would repeat every case.
    assert cli_suite_errors(cli_aggregate, [*complete, 'bash test/test.sh']) == [
        'test/test.sh is a parity entry and must not duplicate the sharded CLI cases',
    ]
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
    # A gate that could miss a failed or cancelled dependency is reported.
    skippable = mutated(scratch, 'skippable.yml', WORKFLOW, f'{GATE_NEEDS}\n{GATE_ALWAYS}\n', GATE_NEEDS + '\n')
    expect(check(MAKEFILE, skippable, TESTS), GATE_ERROR)
    missing_parity = mutated(scratch, 'missing-parity.yml', WORKFLOW, GATE_NEEDS, '    needs: suite')
    expect(check(MAKEFILE, missing_parity, TESTS), GATE_ERROR)
    # These are inert workflow fixtures. Do not execute the modified jobs.
    gate_step = GATE_STEP + '\n'
    job_always = f'{GATE_NEEDS}\n{GATE_ALWAYS}\n'
    for name, old, new in (
        ('job-continue-on-error', job_always, job_always + '    continue-on-error: true\n'),
        ('job-skips', job_always, GATE_NEEDS + '\n    if: false\n'),
        ('job-without-runner', job_always + '    runs-on: ubuntu-latest\n', job_always),
        ('step-continue-on-error', gate_step, gate_step + '        continue-on-error: true\n'),
        ('step-skips', gate_step, gate_step + '        if: false\n'),
    ):
        changed_gate = mutated(scratch, f'{name}.yml', WORKFLOW, old, new)
        expect(check(MAKEFILE, changed_gate, TESTS), GATE_ERROR)
    duplicate_gate = mutated(scratch, 'duplicate-gate.yml', WORKFLOW, f'{GATE_HEADER}\n',
                             f'{GATE_HEADER}\n{GATE_JOB}\n\n{GATE_HEADER}\n')
    expect(check(MAKEFILE, duplicate_gate, TESTS), GATE_ERROR)
    wrong_trigger = mutated(scratch, 'wrong-parity-trigger.yml', WORKFLOW, PARITY_CONDITION,
                            "    if: github.event_name == 'push'")
    expect(check(MAKEFILE, wrong_trigger, TESTS), 'complete CI does not call Linux parity except on staging dispatches')
    for name, old, new in (
        ('lenient-suite', '[ "$SUITE_RESULT" = success ]', '[ "$SUITE_RESULT" != failure ]'),
        ('ignored-parity', '[ "$PARITY_RESULT" = success ]', '[ "$PARITY_RESULT" = success ] || true'),
        ('wrong-result', 'PARITY_RESULT: ${{ needs.linux-parity.result }}',
         'PARITY_RESULT: ${{ needs.suite.result }}'),
        ('wide-exception', '[ "$EVENT" = workflow_dispatch ]', '[ "$EVENT" != push ]'),
    ):
        changed_gate = mutated(scratch, f'{name}.yml', WORKFLOW, old, new)
        expect(check(MAKEFILE, changed_gate, TESTS), GATE_ERROR)
    for event in ('pull_request', 'push', 'workflow_dispatch'):
        for suite in ('success', 'failure', 'cancelled', 'skipped'):
            for parity in ('success', 'failure', 'cancelled', 'skipped'):
                result = subprocess.run(['bash', '-c', GATE_SCRIPT], capture_output=True, check=False,
                                        env=dict(os.environ, EVENT=event, SUITE_RESULT=suite, PARITY_RESULT=parity))
                expected = suite == 'success' and parity == ('skipped' if event == 'workflow_dispatch' else 'success')
                assert (result.returncode == 0) == expected, (event, suite, parity, result)
    # A bash-compatibility shard that builds its own interpreters again is reported.
    rebuilt = mutated(scratch, 'rebuilt.yml', WORKFLOW, ' --interpreters bash-interpreters', '')
    expect(check(MAKEFILE, rebuilt, TESTS), 'the bash-compatibility shards do not reuse the interpreters')
    # Equivalent YAML values and interpreter flags are meaningful coverage.
    failed_fixtures = []
    floor_entry = f"          - {{release: '{FLOOR}', target: {shards[0]}}}\n"
    for name, alternate in (
        ('flow-floor', f'          - {{target: "{shards[0]}", "release": {FLOOR}}} # same entry\n'),
        ('block-floor', f"          - target: '{shards[0]}'\n            release: \"{FLOOR}\"\n"),
    ):
        alternate_floor = mutated(scratch, f'{name}.yml', WORKFLOW, floor_entry, alternate)
        if check(MAKEFILE, alternate_floor, TESTS):
            failed_fixtures.append(name)

    for line, expected_path in (
        ('python3 -u -B test/example.py', 'test/example.py'),
        ('bash -e -- test/example.sh --fixture', 'test/example.sh'),
        ('python3 scripts/roadmap.py --check', 'scripts/roadmap.py'),
        ('python3 scripts/other.py test/example.py', None),
        ('python3 -c "pass" test/example.py', None),
        ('bash -n test/example.sh', None),
        ('python3 -O test/example.py', None),
        ('bash test/../scripts/other.sh', None),
    ):
        if suite_file(line) != expected_path:
            failed_fixtures.append(line)

    # Keep the old declaration in an inert comment. The active value is wrong.
    for name, old, changed, error in (
        ('suite-target', '          TARGET: ${{ matrix.target }}',
         '          TARGET: other', 'the suite job does not run its matrix target'),
        ('suite-command', '        run: python3 scripts/docker-run.py make "$TARGET"',
         '        run: make "$TARGET"', 'the suite job does not run its matrix target'),
        ('suite-receipt', '          name: test-docker-receipts-${{ matrix.target }}',
         '          name: test-docker-receipts-shared', 'the suite job does not upload receipts'),
        ('bash-target-command',
         '        run: python3 scripts/docker-run.py python3 scripts/bash-compatibility.py test --interpreters bash-interpreters --full --suite-target "$SHARD"',
         '        run: python3 scripts/docker-run.py python3 scripts/bash-compatibility.py test --interpreters bash-interpreters --full',
         'the bash-compatibility job does not run its shard'),
        ('bash-receipt', '          name: bash-compatibility-${{ matrix.shard }}-receipts',
         '          name: bash-compatibility-shared-receipts', 'the bash-compatibility job does not upload receipts'),
        ('floor-target', '          TARGET: ${{ matrix.target }}', '          TARGET: other',
         'the git-compatibility job does not run its floor shard'),
    ):
        job_name = {'suite': 'suite', 'bash': 'bash-compatibility', 'floor': 'git-compatibility'}[name.split('-')[0]]
        original = job(WORKFLOW.read_text(), job_name)
        assert original.count(old + '\n') == 1, (name, old)
        changed_job = original.replace(old + '\n', changed + f' # {old.strip()}\n', 1)
        altered = mutated(scratch, f'{name}.yml', WORKFLOW, original, changed_job)
        if not any(error in detail for detail in check(MAKEFILE, altered, TESTS)):
            failed_fixtures.append(name)
    assert not failed_fixtures, f'unhandled shard fixtures: {failed_fixtures}'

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

    # A fast-tier suite that the complete tier does not run is reported, so the fast tier never covers more.
    fast = re.search(r'^FAST_TIER := (.+)$', MAKEFILE.read_text(), re.MULTILINE).group(1).split()
    extra = mutated(scratch, 'extra.mk', MAKEFILE, 'FAST_TIER := ', 'FAST_TIER := test/unicode-missing-locale.sh ')
    expect(check(extra, WORKFLOW, TESTS), 'test/unicode-missing-locale.sh is in the fast tier but not in the complete tier')
    doubled = mutated(scratch, 'doubled.mk', MAKEFILE, 'FAST_TIER := ', f'FAST_TIER := {fast[0]} ')
    expect(check(doubled, WORKFLOW, TESTS), f'{fast[0]} is in the fast tier more than once')
    # A complete-tier suite dropped from every shard is reported even when the fast tier still runs it.
    first_fast_command = next(line for line in complete if suite_file(line) == fast[0])
    unshard = mutated(scratch, 'unshard.mk', MAKEFILE, f'\t{first_fast_command}\n', '')
    expect(check(unshard, WORKFLOW, TESTS), f'{fast[0]} is in no shard')
    # A fast tier wired to CI is reported.
    wired = mutated(scratch, 'wired.yml', WORKFLOW, '[lint-container, ', '[lint-container, check-fast, ')
    expect(check(MAKEFILE, wired, TESTS), 'the workflow mentions check-fast')
    # These are inert fixture strings. The check must reject every statement without running the hook.
    roadmap = 'python3 scripts/roadmap.py --check\n'
    disallowed = (
        'while make lint; do :; done', 'until make lint; do :; done', ': `make lint`',
        'sudo make lint', 'xargs make lint', 'bash -c "make lint"', '${MAKE} lint',
        'make check-fast', 'python3 scripts/docker-run.py make test-container', 'make lint',
        'true && make test', 'docker ps', 'if make test; then :; fi', "echo 'x'; make test",
    )
    checked = {}
    for index, statement in enumerate(disallowed):
        hooks = scratch / f'hooks-wrapper-{index}'
        shutil.copytree(HOOKS, hooks)
        mutated(hooks, 'pre-push', HOOKS / 'pre-push', roadmap, f'{roadmap}{statement}\n')
        checked[statement] = hook_errors(hooks)
    assert checked == {
        statement: [f'scripts/hooks/pre-push has an unsupported host hook statement: {statement!r}']
        for statement in disallowed
    }, checked
    inert = scratch / 'hooks-inert'
    shutil.copytree(HOOKS, inert)
    mutated(inert, 'pre-push', HOOKS / 'pre-push', roadmap, '  # ${MAKE} lint\n\n  ' + roadmap)
    assert hook_errors(inert) == []
    unfixed = scratch / 'hooks-unfixed-checkout'
    shutil.copytree(HOOKS, unfixed)
    mutated(unfixed, 'pre-push', HOOKS / 'pre-push', 'cd "${top}"\n', '')
    assert hook_errors(unfixed) == ['scripts/hooks/pre-push does not run the supported host statements in order exactly once']
    extra_hook = scratch / 'hooks-extra'
    shutil.copytree(HOOKS, extra_hook)
    (extra_hook / 'post-commit').write_text('#!/usr/bin/env bash\nmake lint\n')
    assert hook_errors(extra_hook) == ['scripts/hooks/post-commit is not a supported host hook file']
    interpreter = scratch / 'hooks-interpreter'
    shutil.copytree(HOOKS, interpreter)
    mutated(interpreter, 'pre-commit', HOOKS / 'pre-commit', '#!/usr/bin/env bash', '#!/bin/sh')
    assert hook_errors(interpreter) == ['scripts/hooks/pre-commit does not start with the supported Bash shebang']
    structure = {}
    for label, name, old, new in (
        ('omitted', 'pre-push', roadmap, ''),
        ('duplicated', 'pre-push', roadmap, roadmap * 2),
        ('unmatched', 'lint-host.sh', '\n}\n', '\n}\n}\n'),
    ):
        hooks = scratch / f'hooks-{label}'
        shutil.copytree(HOOKS, hooks)
        mutated(hooks, name, HOOKS / name, old, new)
        structure[label] = hook_errors(hooks)
    for name, newline in (('crlf', b'\r\n'), ('cr', b'\r')):
        hooks = scratch / f'hooks-{name}'
        shutil.copytree(HOOKS, hooks)
        hook = hooks / 'pre-commit'
        hook.write_bytes(hook.read_bytes().replace(b'\n', newline))
        structure[name] = hook_errors(hooks)
    assert structure == {
        'omitted': ['scripts/hooks/pre-push does not run the supported host statements in order exactly once'],
        'duplicated': ['scripts/hooks/pre-push does not run the supported host statements in order exactly once'],
        'unmatched': ['scripts/hooks/lint-host.sh does not run the supported host statements in order exactly once'],
        'crlf': ['scripts/hooks/pre-commit must use LF newlines'],
        'cr': ['scripts/hooks/pre-commit must use LF newlines'],
    }, structure
    silent = scratch / 'hooks-silent'
    shutil.copytree(HOOKS, silent)
    mutated(silent, 'pre-push', HOOKS / 'pre-push', "\necho 'pre-push: host checks passed;", "\n: 'pre-push: host checks passed;")
    notice = ": 'pre-push: host checks passed; next, run make check-fast before marking a pull request ready'"
    assert hook_errors(silent) == [
        f'scripts/hooks/pre-push has an unsupported host hook statement: {notice!r}',
        'the pre-push hook must contain exactly one final echo naming make check-fast',
    ]
    # The next-step line must be the last one, not merely present.
    early = scratch / 'hooks-early'
    shutil.copytree(HOOKS, early)
    mutated(early, 'pre-push', HOOKS / 'pre-push', roadmap, '')
    (early / 'pre-push').write_text((early / 'pre-push').read_text() + roadmap)
    assert hook_errors(early) == ['the pre-push hook must contain exactly one final echo naming make check-fast']
    repeated = scratch / 'hooks-repeat-notice'
    shutil.copytree(HOOKS, repeated)
    mutated(repeated, 'pre-push', HOOKS / 'pre-push', roadmap, roadmap + "echo 'run make check-fast next'\n")
    assert hook_errors(repeated) == ['the pre-push hook must contain exactly one final echo naming make check-fast']
    # A fast-tier receipt proves only the clean commit it names, with the same suites, after a pass.
    spec = importlib.util.spec_from_file_location('check_fast', CHECK_FAST)
    check_fast = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(check_fast)
    receipt = {'commit': 'a' * 40, 'suites': fast, 'exit_code': 0,
               'summary': f'test-tier: {len(fast)} suites in 48.7 s, 0 failed, 15 skipped'}
    assert check_fast.reusable(receipt, 'a' * 40, True, fast)
    assert not check_fast.reusable(receipt, 'b' * 40, True, fast), 'another commit'
    assert not check_fast.reusable(receipt, 'a' * 40, False, fast), 'a dirty checkout'
    assert not check_fast.reusable(receipt, 'a' * 40, True, fast[1:]), 'other suites'
    assert not check_fast.reusable({**receipt, 'exit_code': 1}, 'a' * 40, True, fast), 'a failed run'
    assert not check_fast.reusable(None, 'a' * 40, True, fast), 'an unreadable receipt'
    assert not check_fast.reusable({k: v for k, v in receipt.items() if k != 'summary'}, 'a' * 40, True, fast), 'no total line'
    assert not check_fast.reusable({**receipt, 'summary': 'test-tier: 28 suites in 48.7 s, 1 failed, 15 skipped'},
                                   'a' * 40, True, fast), 'a failed total line'
    assert check_fast.fast_tier(MAKEFILE) == fast
    # A checkout that changed during the run gets no receipt, and push-verified (--require-commit) then fails.
    assert check_fast.settle(True, 'a' * 40, True, 'a' * 40, True) == (True, 0)
    assert check_fast.settle(False, 'a' * 40, True, 'a' * 40, True) == (True, 0)
    assert check_fast.settle(True, 'a' * 40, True, 'b' * 40, True) == (False, 1), 'a new commit during the run'
    assert check_fast.settle(True, 'a' * 40, True, 'a' * 40, False) == (False, 1), 'an edit during the run'
    assert check_fast.settle(False, 'a' * 40, True, 'b' * 40, True) == (False, 0), 'a plain run is still a pass'
    assert check_fast.settle(False, 'a' * 40, False, 'a' * 40, False) == (False, 0), 'a dirty checkout gets no receipt'
    # Model the exact interleaving without racing two processes or contacting Docker.
    # The fake replaces both shared files with another successful run of the same command before returning.
    receipt_checkout = scratch / 'receipt-checkout'
    receipt_scripts = receipt_checkout / 'scripts'
    receipt_scripts.mkdir(parents=True)
    (receipt_checkout / 'Makefile').write_text('FAST_TIER := test/example.py\n')
    (receipt_scripts / 'docker-run.py').write_text(f'''import fcntl
import json
import os
import runpy
import sys
from pathlib import Path

receipts = Path('.test-results')
receipts.mkdir(exist_ok=True)
log = receipts / 'latest.log'
mode = Path('mode').read_text()
if mode == 'failed':
    sys.exit(7)

def write_shared(image, archive, result):
    isolation = {{'command': sys.argv[1:], 'image': image, 'source_archive_sha256': archive}}
    (receipts / 'isolation.json').write_text(json.dumps(isolation))
    log.write_text(f'PASS test/example.py {{result}} s\\ntest-tier: 1 suites in {{result}} s, 0 failed, 0 skipped\\n')
    return isolation

with (receipts / '.run.lock').open('a') as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    original = write_shared('original-image', 'original-archive', '1.0')
    if mode != 'missing' and 'GIT_LOCKS_FAST_EVIDENCE_FD' in os.environ:
        runner = runpy.run_path({str(ROOT / 'scripts/docker-run.py')!r})
        runner['capture_fast_evidence'](original, log)
with (receipts / '.run.lock').open('a') as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    write_shared('other-image', 'other-archive', '9.0')
''')
    runner_mode = receipt_checkout / 'mode'
    runner_mode.write_text('replace')
    check_fast.ROOT = receipt_checkout
    check_fast.RECEIPTS = receipt_checkout / '.test-results' / 'check-fast'
    check_fast.state = lambda: ('a' * 40, True)
    assert check_fast.main([]) == 0
    published = check_fast.load(check_fast.RECEIPTS / ('a' * 40 + '.json'))
    assert (published['image'], published['source_archive_sha256'], published['summary'], published['results']) == (
        'original-image', 'original-archive',
        'test-tier: 1 suites in 1.0 s, 0 failed, 0 skipped', ['PASS test/example.py 1.0 s'],
    ), published
    runner_mode.write_text('missing')
    check_fast.state = lambda: ('b' * 40, True)
    assert check_fast.main([]) == 1, 'same-command shared files are not an invocation-owned handoff'
    assert not (check_fast.RECEIPTS / ('b' * 40 + '.json')).exists()
    runner_mode.write_text('failed')
    check_fast.state = lambda: ('c' * 40, True)
    assert check_fast.main([]) == 7, 'the runner status survives a prior successful run'
    assert not (check_fast.RECEIPTS / ('c' * 40 + '.json')).exists()

    # Interleave two writers at rename without making the test depend on thread scheduling.
    destination = check_fast.RECEIPTS / 'overlap.json'
    staging = []
    replace = Path.replace

    def overlap(source, target):
        staging.append(source)
        if len(staging) == 1:
            check_fast.write_receipt(target, {'run': 'second'})
            assert check_fast.load(target) == {'run': 'second'}
        return replace(source, target)

    with patch.object(Path, 'replace', overlap):
        check_fast.write_receipt(destination, {'run': 'first'})
    assert len(set(staging)) == 2 and all(not path.exists() for path in staging), staging
    assert check_fast.load(destination) == {'run': 'first'}
    # An entry point whose executable bit disagrees with its shebang is reported, both ways.
    (scratch / 'test').mkdir(exist_ok=True)
    (scratch / 'scripts').mkdir()
    (scratch / 'test' / 'bare.sh').write_text('#!/usr/bin/env bash\n')
    (scratch / 'test' / 'bare.sh').chmod(0o644)
    (scratch / 'scripts' / 'module.py').write_text('"""A module."""\n')
    (scratch / 'scripts' / 'module.py').chmod(0o755)
    mode_errors = modes(scratch)
    expect(mode_errors, 'test/bare.sh starts with #! but is not executable')
    expect(mode_errors, 'scripts/module.py is executable but does not start with #!')

    # A Python lint that ignores ruff's findings, skips when ruff is missing, drops its Docker guard or is not run
    # by lint-container is reported.
    for name, old, new, needle in (
            ('ignored', '\t@ruff check --no-cache --quiet\n', '\t@ruff check --no-cache --quiet || true\n', 'lint-python is not the Docker guard'),
            ('skipped', 'exit 1; }\n\t@ruff check --no-cache --quiet', 'exit 0; }\n\t@ruff check --no-cache --quiet', 'lint-python is not the Docker guard'),
            ('unguarded', '\t@node scripts/require-docker.mjs\n\t@command -v ruff', '\t@command -v ruff',
             'lint-python is not the Docker guard'),
            ('unrun', 'lint-container: lint-python\n', 'lint-container:\n', 'lint-container does not run lint-python')):
        expect(check(mutated(scratch, f'lint-python-{name}.mk', MAKEFILE, old, new), WORKFLOW, TESTS), needle)
    # The real lint-python target, run with only bash and node on PATH: without ruff it fails naming ruff and runs
    # nothing; a ruff that reports findings fails it; a clean ruff passes, called with the quiet and cache-free flags.
    make = shutil.which('make')
    tools = scratch / 'lint-python-bin'
    tools.mkdir()
    for tool in ('bash', 'node'):
        (tools / tool).symlink_to(shutil.which(tool))
    calls = scratch / 'ruff-calls'
    lint_env = dict(os.environ, PATH=str(tools))
    for name in ('MAKEFLAGS', 'GNUMAKEFLAGS', 'MFLAGS'):
        lint_env.pop(name, None)

    def lint_python(status=None):
        ruff = tools / 'ruff'
        if status is None:
            ruff.unlink(missing_ok=True)
        else:
            ruff.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >>"{calls}"\nexit {status}\n')
            ruff.chmod(0o755)
        return subprocess.run([make, '--no-print-directory', '-f', str(MAKEFILE), 'lint-python'], cwd=ROOT, env=lint_env,
                              text=True, capture_output=True, check=False)

    missing = lint_python()
    assert missing.returncode != 0, missing
    assert 'lint-python: ruff is not on PATH' in missing.stderr, missing
    assert not calls.exists(), 'a missing ruff ran something'
    findings = lint_python(1)
    assert findings.returncode != 0, findings
    clean = lint_python(0)
    assert clean.returncode == 0 and not clean.stdout and not clean.stderr, clean
    assert calls.read_text().splitlines() == ['check --no-cache --quiet'] * 2, calls.read_text()

print(f'Fast tier: {len(fast)} suites, all in the complete tier and none in CI or a git hook; entry-point modes match their shebangs')
print(f'Test shards: {len(shards)} shards cover every suite exactly once; lint-and-test requires all of them')
print('Python lint: lint-container runs the pinned ruff check, which fails naming ruff when ruff is missing')
