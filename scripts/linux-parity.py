#!/usr/bin/env python3
"""Run the complete tier's shared CLI suites against both Linux executables."""

import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import ctypes
import hashlib
import json
import multiprocessing
import os
import platform
import re
import runpy
import shutil
import signal
import sys

# These suites verify the test machinery or the reference build, not the shared CLI.
REFERENCE_ONLY = {
    'test/docker-boundary.py': 'Docker isolation guard',
    'test/docker-resources.py': 'Docker resource limits',
    'test/docker-slots.py': 'Docker slot admission',
    'test/release-verify.py': 'release verifier and signed-input harness',
    'test/release-intent.py': 'release workflow and tag policy',
    'test/evidence-verifier.py': 'evidence verifier',
    'test/parity-results.py': 'parity reporting and evidence classification',
    'test/build-help.py': 'generated Bash script help',
    'test/install.py': 'Bash executable installation',
    'test/git-floor-docs.py': 'Git floor documentation',
    'test/output-doc-tables.py': 'output contract documentation',
    'scripts/roadmap.py': 'planning graph',
    'test/planning-graph.py': 'planning graph',
    'test/workflow-pins.py': 'workflow policy',
    'test/unicode-locale-calibration.sh': 'Unicode suite oracle calibration',
    'test/root-cas-calibration.py': 'Bash publication fault calibration (#173)',
    'test/directory-token-churn.sh': 'benchmark fixture calibration (#154)',
    'test/observation/receipt-controls.py': 'mocked observation reporting',
    'test/observation/study.py': 'observation experiment (#173)',
}
TOPICS = {
    'test/acquisition-identity.py': ['acquisition-identity', 'semaphore-slots'],
    'test/input-contract.py': ['malformed-invocations', 'store-side-effects'],
    'test/literal-paths.sh': ['literal-paths'],
    'test/root-refs.py': ['packed-roots', 'symbolic-roots', 'damaged-roots'],
    'test/state-coherence.py': ['sha1', 'sha256', 'store-interoperability'],
    'test/store-environment.py': ['sha1', 'sha256', 'store-selection-environment'],
    'test/store-recovery.py': ['offline-migration', 'offline-recovery'],
    'test/store-selection.py': ['store-selection-environment'],
    # The concurrency and integrity suites exercise these topics after the CLI
    # suite split. Keep the aggregate label while it remains a parity recipe.
    'test/test.sh': ['families', 'semaphore-slots', 'acquisition-identity'],
    'test/cli-suite-concurrency.sh': ['families', 'semaphore-slots', 'acquisition-identity'],
    'test/cli-suite-integrity.sh': ['families', 'semaphore-slots', 'acquisition-identity'],
    'test/unicode-locale.sh': ['unicode-paths'],
    'test/wrapper-lifecycle.py': ['wrapper-lifecycle'],
}
CONFIGURATION_WITNESSES = {
    'test/state-coherence.py': {
        'object-format=sha1': 'SHA-1 state publication',
        'object-format=sha256': 'SHA-256 state publication',
        'migration=offline': 'offline migration preserved object identity',
    },
    'test/input-contract.py': {
        'invocation=unknown-command': 'F-unknown-command',
    },
    'test/output-contract.py': {
        'difference=D1': 'usage-errors',
    },
    'test/wrapper-lifecycle.py': {
        'wrapper=failing-ps': 'failing ps preserves the terminal ownership contract',
        'wrapper=denied-ps': 'denied ps preserves the terminal ownership contract',
    },
    'test/root-refs.py': {
        'root=packed': 'packed root remains valid authority',
        **{f'root=symbolic-{mode}': f'damaged root: {mode}'
           for mode in ('dangling', 'chain', 'cycle', 'resolved')},
        **{f'root=damaged-{mode}': f'damaged root: {mode}'
           for mode in ('empty', 'malformed', 'missing-object')},
    },
}

UNAVAILABLE = re.compile(r'^([1-9][0-9]*) success fixtures are not available in this candidate yet: (.*)$', re.MULTILINE)
UNICODE_SKIP = re.compile(r'^[0-9]+ passed, 0 failed, [1-9][0-9]* skipped$', re.MULTILINE)
CONTRACT = 'https://github.com/git-stunts/locks/blob/main/docs/contract.md#deliberate-differences-from-the-bash-reference'
CELL_TIMEOUT = 300
SCHEDULE_REPEATS = 50
SCHEDULES = {
    'root-conflict': ('test/state-coherence.py', ('--schedule', 'root-conflict'), 'root-conflict'),
    'root-stale': ('test/state-coherence.py', ('--schedule', 'root-stale'), 'root-stale'),
    'cancel-admission': ('test/wrapper-lifecycle.py', ('publication boundary cancel',), 'publication boundary cancel'),
    'cancel-child': ('test/wrapper-lifecycle.py', ('forward signal 15',), 'forward signal 15'),
    'cancel-cleanup': (
        'test/wrapper-lifecycle.py', ('publication boundary cleanup-cancel',), 'publication boundary cleanup-cancel',
    ),
    'stale-acquisition': ('test/acquisition-identity.py', ('--case', 'stale-acquisition'), 'stale-acquisition'),
    'family-child-wins': ('test/state-coherence.py', ('--schedule', 'family-child-wins'), 'family-child-wins'),
    'family-replacement-wins': (
        'test/state-coherence.py', ('--schedule', 'family-replacement-wins'), 'family-replacement-wins',
    ),
    'semaphore-contention': (
        'test/wrapper-lifecycle.py',
        ('weighted stale admission refuses late capacity',),
        'weighted stale admission refuses late capacity',
    ),
}


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, body):
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(body, indent=2) + '\n')
    temporary.replace(path)


def build_metadata(input_dir, revision):
    candidate = input_dir / 'git-locks-preview'
    metadata = input_dir / 'preview-build.json'
    if not candidate.exists() and not metadata.exists():
        return None
    if not all(path.is_file() for path in (candidate, metadata, input_dir / 'renewal.txt')) or not os.access(candidate, os.X_OK):
        raise SystemExit('parity: the preview needs an executable and its build receipt')
    result = json.loads(metadata.read_text())
    if result['source_commit'] != revision or result['sha256'] != digest(candidate):
        raise SystemExit('parity: preview build receipt does not match the source or executable')
    return result


def preview_startup(binary, directory):
    if binary is None:
        return {'outcome': 'unrun', 'reason': 'verified Rust preview executable unavailable', 'log': None}
    log = directory / 'logs' / 'rust-startup.log'
    log.parent.mkdir(parents=True, exist_ok=True)
    reason = None
    with log.open('w') as stream:
        try:
            result = subprocess.run([str(binary), 'version'], cwd=ROOT, stdout=stream,
                                    stderr=subprocess.STDOUT, check=False, timeout=15)
        except (OSError, subprocess.TimeoutExpired) as error:
            reason = f'preview version could not run: {type(error).__name__}'
            print(error, file=stream)
        else:
            if result.returncode:
                reason = f'preview version exited {result.returncode}'
    return {'outcome': 'failed' if reason else 'passed', 'reason': reason, 'log': log.relative_to(directory).as_posix()}


def fixture_outcome(suite, implementation, code, text, differences):
    if code != 0:
        return 'failed', f'fixture command exited {code}'
    if suite == 'test/input-contract.py':
        if skipped := UNAVAILABLE.search(text):
            return 'unrun', f'{skipped[1]} preview fixtures unavailable: {skipped[2]}'
        if implementation == 'bash' and differences:
            return 'deliberate-difference', f'registered expectations: {", ".join(differences)} ({CONTRACT})'
    if suite == 'test/unicode-locale.sh' and UNICODE_SKIP.search(text):
        return 'unrun', 'Unicode integration was skipped by the fixture'
    return 'passed', None


def configuration_outcome(case, text, suite_outcome):
    label = case['witness']
    lines = text.splitlines()
    failure = f'FAIL {label}'
    if 'schedule' in case['configuration']:
        if any(line == failure or line.startswith((f'{failure} ', f'FAIL wrapper ({label}):')) for line in lines):
            return 'failed', f'fixture reported a failed schedule: {label}'
        if suite_outcome != 'passed':
            return 'failed', f'schedule command outcome was {suite_outcome}'
        count = lines.count(f'PASS {label}')
        if count != 1:
            return 'failed', f'expected one result for {label}, found {count}'
        return 'passed', None
    if any(line == failure or line.startswith(f'{failure} ') for line in lines):
        return 'failed', f'fixture reported a failed case: {label}'
    if f'PASS {label}' in lines:
        configuration = case['configuration']['case']
        if configuration == 'difference=D1':
            return 'deliberate-difference', f'D1 ({CONTRACT})'
        if configuration in ('wrapper=failing-ps', 'wrapper=denied-ps'):
            if suite_outcome != 'passed':
                return 'failed', f'wrapper suite outcome was {suite_outcome}'
            contract = CONTRACT.split('#', 1)[0] + '#terminal-ownership-when-ps-is-unavailable'
            return 'deliberate-difference', f'X46 ({contract})'
        return 'passed', None
    if suite_outcome == 'passed':
        return 'failed', f'fixture omitted its expected case result: {label}'
    return 'unrun', f'no result for {label}; suite outcome was {suite_outcome}'


def shared_recipes(recipes):
    return {name: recipe for name, recipe in recipes.items() if name not in REFERENCE_ONLY}


def shared_recipe(fixture, recipe, implementation):
    if fixture in ('test/input-contract.py', 'test/output-contract.py'):
        return f'{recipe} --shared'
    if fixture == 'test/store-failures.py' and implementation == 'rust':
        return f'{recipe} --retry-clock in-process'
    if fixture == 'test/store-maintenance.py' and implementation == 'rust':
        return f'{recipe} --rust-gc-wait'
    return recipe


def supervise_fixture(command, env, stream, timeout, result):
    # A private Linux subreaper adopts orphaned grandchildren from every
    # session in this fixture. No sibling fixture belongs to this process.
    libc = ctypes.CDLL(None, use_errno=True)
    pr_set_child_subreaper = 36
    if libc.prctl(pr_set_child_subreaper, 1, 0, 0, 0) != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))
    children = Path(f'/proc/self/task/{os.getpid()}/children')
    children.read_text()  # Require ownership information before starting.
    process = subprocess.Popen(command, cwd=ROOT, env=env, stdout=stream,
                               stderr=subprocess.STDOUT, start_new_session=True)
    try:
        code = process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        code = None
    finally:
        process.kill()  # A completed Popen has already recorded its exit code.
        process.wait()
        # Reaping a parent can expose another generation. A direct child's PID
        # remains exclusively its own until this single-threaded supervisor waits.
        while owned := children.read_text().split():
            for value in owned:
                pid = int(value)
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
    result.send(code)


def run_fixture(command, binary, log):
    env = dict(os.environ)
    env.pop('LOCKS_TEST_CANDIDATE', None)
    if binary is not None:
        env['LOCKS_TEST_CANDIDATE'] = str(binary)
    log.parent.mkdir(parents=True, exist_ok=True)
    context = multiprocessing.get_context('fork')
    with log.open('w') as stream:
        receiver, sender = context.Pipe(duplex=False)
        with receiver, sender:
            worker = context.Process(target=supervise_fixture, args=(command, env, stream, CELL_TIMEOUT, sender))
            worker.start()
            worker.join()
            if worker.exitcode != 0:
                raise RuntimeError(f'cell supervisor exited {worker.exitcode}')
            code = receiver.recv()
    return code


def run_cell(row, recipe, binary, directory, differences):
    log = directory / 'logs' / row['implementation'] / Path(row['fixture']).with_suffix('.log')
    code = run_fixture(['bash', '-c', recipe], binary, log)
    if code is None:
        outcome, reason = 'failed', f'fixture exceeded the {CELL_TIMEOUT}-second runner bound'
    else:
        outcome, reason = fixture_outcome(row['fixture'], row['implementation'], code,
                                          log.read_text(errors='replace'), differences)
    row.update(outcome=outcome, reason=reason, log=log.relative_to(directory).as_posix())
    print(f'parity {row["implementation"]} {row["fixture"]}: {outcome}', flush=True)


def run_schedule(row, arguments, binary, directory, checkpoint, repeats=SCHEDULE_REPEATS):
    name = row['configuration']['schedule']
    command = [sys.executable, row['fixture'], *arguments]
    attempts = row['attempts']
    for index in range(1, repeats + 1):
        log = directory / 'logs' / 'schedules' / row['implementation'] / name / f'{index:02d}.log'
        code = run_fixture(command, binary, log)
        if code is None:
            outcome, reason = 'failed', f'schedule exceeded the {CELL_TIMEOUT}-second runner bound'
        elif code != 0:
            outcome, reason = 'failed', f'schedule command exited {code}'
        else:
            outcome, reason = configuration_outcome(row, log.read_text(errors='replace'), 'passed')
        attempts.append({
            'iteration': index, 'outcome': outcome, 'reason': reason, 'exit_code': code,
            'log': log.relative_to(directory).as_posix(),
        })
        if outcome == 'failed':
            row.update(outcome=outcome, reason=f'repeat {index}: {reason}')
        elif index == repeats:
            row.update(outcome='passed', reason=None)
        else:
            row.update(outcome='unrun', reason=f'{index}/{repeats} repeats completed')
        checkpoint()
        if outcome == 'failed':
            break
    print(f'parity {row["implementation"]} schedule {name}: {row["outcome"]} ({len(attempts)}/{repeats})', flush=True)
    return code is None


def run_schedules(body, candidate, rust_ready, directory, report):
    def checkpoint():
        write_json(report, body)

    for row in body.get('schedules', []):
        if row['implementation'] == 'rust' and not rust_ready:
            continue
        binary = candidate if row['implementation'] == 'rust' else None
        arguments = SCHEDULES[row['configuration']['schedule']][1]
        timed_out = run_schedule(row, arguments, binary, directory, checkpoint)
        if timed_out:
            # The fixture may have launched candidates in another session.
            # Leave teardown to the guarded container before running more work.
            break


def receipt(directory, revision, tools, recipes, report, input_dir, preview, implementation):
    source = ['bin/git-locks', 'Makefile', 'Cargo.lock', 'scripts/docker/Dockerfile', 'test/input-contract.json', *recipes]
    script_names = ['scripts/linux-parity.py', 'scripts/test-tier.py', 'test/candidate.py', 'test/candidate.sh']
    signed = json.loads(report.read_text())['signed_candidate'] if (directory / 'signed').is_dir() else None
    if signed:
        if digest(input_dir / signed['filename']) != signed['sha256']:
            raise SystemExit('parity: signed Linux executable changed while running the fixtures')
        source.append('README.md')
        script_names.append('scripts/signed-parity-input.py')

    def copy_to(name, group):
        target = directory / group / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / name, target)
        return target.relative_to(directory).as_posix(), digest(target)

    source_files = dict(copy_to(name, 'source') for name in source)
    scripts = dict(copy_to(name, 'harness') for name in (*script_names, 'scripts/git-compatibility.py'))
    inventory = {
        path.relative_to(directory).as_posix(): digest(path)
        for path in (directory / 'logs').rglob('*.log')
    }
    inventory[report.name] = digest(report)
    if signed:
        inventory.update((file.relative_to(directory).as_posix(), digest(file)) for file in (directory / 'signed').iterdir())
    if preview:
        inventory.update(copy_to((input_dir / name).relative_to(ROOT), 'build')
                         for name in ('preview-build.json', 'renewal.txt'))
    pending = directory / '.receipt.pending.json'
    write_json(pending, {
        'schema': 'git-locks-evidence-receipt/1',
        'implementation': {'both': 'differential', 'bash': 'bash-reference', 'rust': 'rust-candidate'}[implementation],
        'source': {'revision': revision, 'files': source_files},
        'scripts': scripts,
        'tools': {name: {'version': version} for name, version in tools.items()},
        'fixture_seed': 'as declared by each retained fixture',
        'command': ['python3', 'scripts/linux-parity.py', *sys.argv[1:]],
        'environment': {'platform': 'linux', 'worker': 'guarded Docker'},
        'artifacts': inventory,
    })
    try:
        subprocess.run([sys.executable, 'test/observation/verify-evidence.py', '--root', str(directory),
                        '--pair', pending.name, '.'], cwd=ROOT, check=True)
        pending.replace(directory / 'receipt.json')
    finally:
        pending.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--signed-bundle', type=Path, help='verify and run the signed Linux executable from this bundle')
    parser.add_argument('--signed-verification-sha256', help='verification record hash supplied by the host signed-parity launcher')
    parser.add_argument('--revision', required=True)
    parser.add_argument('--git-profile', choices=('worker', 'floor'), required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--implementation', choices=('bash', 'rust', 'both'), default='both')
    parser.add_argument('--schedules', action='store_true', help='retain 50 guarded repeats of each race and cancellation schedule')
    args = parser.parse_args()
    if not re.fullmatch(r'[0-9a-f]{40}', args.revision):
        parser.error('--revision must be a full commit SHA')
    directory = args.output.resolve()
    if args.signed_bundle is not None and Path('/work/artifacts').resolve() not in directory.parents:
        parser.error('signed parity evidence must be inside /work/artifacts')
    directory.mkdir(parents=True)
    report = directory / 'matrix.json'
    input_dir = ROOT / 'parity-input'
    signed = None
    refusal = None
    if args.signed_bundle is not None:
        if (not re.fullmatch(r'[0-9a-f]{64}', args.signed_verification_sha256 or '')
                or args.implementation == 'bash'):
            parser.error('--signed-bundle needs the host launcher verification hash and a Rust parity selection')
        input_dir = args.signed_bundle.resolve()
        evidence = directory / 'signed'
        evidence.mkdir()
        verify = runpy.run_path(str(ROOT / 'scripts/signed-parity-input.py'))['verify_guarded_linux']
        try:
            candidate, signed = verify(input_dir, args.revision, args.signed_verification_sha256, evidence)
        except (KeyError, OSError, TypeError, ValueError) as error:
            raise SystemExit(f'parity: {error}') from error
        signed['signature']['log'] = 'signed/verification.txt'
        signed['inventory_log'] = 'signed/inventory.log'
        write_json(evidence / 'identity.json', signed)
        if platform.system() != 'Linux' or platform.machine() != 'x86_64':
            refusal = (f'signed {signed["target"]} candidate requires a Linux x86-64 worker; '
                       f'observed {platform.system()} {platform.machine()}, verified {signed["sha256"]}')
        preview = None
    else:
        if args.signed_verification_sha256 is not None:
            parser.error('--signed-verification-sha256 requires --signed-bundle')
        preview = build_metadata(input_dir, args.revision)
        candidate = input_dir / 'git-locks-preview' if preview else None
    implementations = ('bash', 'rust') if args.implementation == 'both' else (args.implementation,)
    if refusal:
        startup = {'outcome': 'unrun', 'reason': refusal, 'log': None}
    elif 'rust' in implementations:
        startup = preview_startup(candidate, directory)
    else:
        startup = {'outcome': 'unrun', 'reason': 'this run selected the Bash executable', 'log': None}
    rust_ready = startup['outcome'] == 'passed'
    recipes = runpy.run_path(str(ROOT / 'scripts/test-tier.py'))['complete_tier']()
    shared = shared_recipes(recipes)
    git = subprocess.check_output(['git', '--version'], text=True).strip()
    bash = subprocess.check_output(['bash', '-c', 'printf "%s" "$BASH_VERSION"'], text=True)
    tools = {'git': git, 'bash': bash, 'python': sys.version.split()[0]}
    rust_input = signed or preview
    if rust_input is not None:
        tools['rustc'] = rust_input['rustc']
    digests = {'bash': digest(ROOT / 'bin/git-locks'), 'rust': rust_input['sha256'] if rust_input else None}
    cells = [
        {
            'source_commit': args.revision,
            'implementation': implementation,
            'fixture': name,
            'configuration': {'platform': 'linux', 'git_profile': args.git_profile, 'topics': TOPICS.get(name, [])},
            'tools': tools,
            'executables_sha256': digests,
            'outcome': 'unrun',
            'reason': refusal or (startup['reason'] if implementation == 'rust' and not rust_ready
                       else 'fixture has not yet completed'),
            'log': None,
        }
        for implementation in implementations
        for name in shared
    ]
    body = {
        'cells': cells,
        'rust_startup': startup,
        'reference_only': {name: reason for name, reason in REFERENCE_ONLY.items() if name in recipes},
        'rust_only': ({**preview['renewal'], 'log': 'build/parity-input/renewal.txt'} if preview and 'rust' in implementations
                      else {'outcome': 'unrun', 'reason': startup['reason']}),
    }
    if signed:
        body['signed_candidate'] = signed
        body['rust_only'] = {'outcome': 'unrun', 'reason': 'source-level Rust renewal tests require a separate source run'}
    configuration_rows = {
        (row['implementation'], row['fixture']): [
            {**row, 'configuration': {**row['configuration'], 'case': configuration}, 'witness': label}
            for configuration, label in CONFIGURATION_WITNESSES.get(row['fixture'], {}).items()
        ]
        for row in cells
    }
    configured_cells = [case for cases in configuration_rows.values() for case in cases]
    body['cells'] = [*cells, *configured_cells]
    schedule_rows = []
    if args.schedules:
        schedule_rows = [
            {
                'source_commit': args.revision,
                'implementation': implementation,
                'fixture': fixture,
                'configuration': {'platform': 'linux', 'git_profile': args.git_profile, 'schedule': name},
                'tools': tools,
                'executables_sha256': digests,
                'witness': witness,
                'outcome': 'unrun',
                'reason': refusal or (startup['reason'] if implementation == 'rust' and not rust_ready else 'schedule has not yet run'),
                'expected_repeats': SCHEDULE_REPEATS,
                'attempts': [],
            }
            for implementation in implementations
            for name, (fixture, _, witness) in SCHEDULES.items()
        ]
        body['schedules'] = schedule_rows
    write_json(report, body)
    if refusal:
        receipt(directory, args.revision, tools, recipes, report, input_dir, preview, args.implementation)
        raise SystemExit(f'parity: {refusal}')
    catalogue = json.loads((ROOT / 'test/input-contract.json').read_text())['fixtures']
    differences = sorted({item for fixture in catalogue for item in fixture.get('bash', {}).get('differences', [])} - {'D7'})
    for row in cells:
        if row['implementation'] == 'rust' and not rust_ready:
            continue
        binary = candidate if row['implementation'] == 'rust' else None
        recipe = shared_recipe(row['fixture'], shared[row['fixture']], row['implementation'])
        run_cell(row, recipe, binary, directory, differences)
        cases = configuration_rows[row['implementation'], row['fixture']]
        if cases:
            text = (directory / row['log']).read_text(errors='replace')
            for case in cases:
                outcome, reason = configuration_outcome(case, text, row['outcome'])
                case.update(outcome=outcome, reason=reason, log=row['log'])
        write_json(report, body)
    renewal_cells = []
    for name, option in (('test/input-contract.py', '--renewal'), ('test/output-contract.py', 'with-failed-renewal')):
        row = {'fixture': name, 'implementation': 'rust-only', 'outcome': 'unrun', 'reason': startup['reason'], 'log': None}
        if signed:
            row.update(source_commit=args.revision, executable_sha256=signed['sha256'])
        if rust_ready:
            run_cell(row, f'{shared[name]} {option}', candidate, directory, [])
        renewal_cells.append(row)
    body['rust_only']['cli_fixtures'] = renewal_cells
    write_json(report, body)
    run_schedules(body, candidate, rust_ready, directory, report)
    receipt(directory, args.revision, tools, recipes, report, input_dir, preview, args.implementation)
    failed = any(row['outcome'] == 'failed' for row in [startup, body['rust_only'], *body['cells'], *renewal_cells])
    return int(failed or any(row['outcome'] != 'passed' for row in schedule_rows))


if __name__ == '__main__':
    sys.exit(main())
