#!/usr/bin/env python3
"""Calibrate the #173 schedule assertions in disposable Bash executables.

Run with: python3 scripts/docker-run.py python3 test/calibration/schedule-calibration.py
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import json
import os
import sys
import tempfile

REFERENCE = ROOT / 'bin/git-locks'
EXPECTED_OLD = br'''printf -v "$1" 'start\nupdate %s %s %s\nprepare\ncommit\n' "${STATE_REF}" "$2" "${STATE_OID}"'''
UNCONDITIONAL = br'''printf -v "$1" 'start\nupdate %s %s\nprepare\ncommit\n' "${STATE_REF}" "$2"'''
ACQUISITION_GUARD = b'''      if [[ -n "${acqs[${i}]}" ]]; then
        have_acq="$(field "${oid}" acquisition)"'''
SKIPPED_GUARD = b'''      if false; then
        have_acq="$(field "${oid}" acquisition)"'''

MUTATIONS = (
    ('unconditional-root-update', EXPECTED_OLD, UNCONDITIONAL, 'state-coherence.py', '--schedule', (
        ('root-conflict', 'the stale writer replaced the competing root'),
        ('root-stale', 'the replan lost the competing claim'),
    )),
    ('skipped-release-acquisition-guard', ACQUISITION_GUARD, SKIPPED_GUARD, 'acquisition-identity.py', '--case', (
        ('stale-acquisition', 'stale acquisition changed the replacement root'),
    )),
)


def run_case(command, case, executable, control, diagnostic=None):
    result = subprocess.run(command, env=dict(os.environ, LOCKS_TEST_CANDIDATE=str(executable)),
                            capture_output=True, text=True, check=False)

    if diagnostic is None:
        matched = result.returncode == 0 and result.stdout.splitlines() == [f'PASS {case}'] and not result.stderr
    elif case == 'stale-acquisition':
        # This fixture asserts authority before inspecting the release result.
        matched = result.returncode == 1 and not result.stdout and any(
            line.startswith(f"AssertionError: ('release', '{diagnostic}',") and '"event":"released"' in line
            for line in result.stderr.splitlines())
    else:
        matched = (result.returncode == 1 and result.stdout.splitlines() == [f'FAIL {case} {diagnostic}']
                   and result.stderr.splitlines()[-1:] == [f'AssertionError: {diagnostic}'])

    return {'control': control, 'case': case, 'exit_code': result.returncode, 'matched': matched,
            'expected_diagnostic': diagnostic, 'stdout': result.stdout, 'stderr': result.stderr}


def main():
    source = REFERENCE.read_bytes()
    receipt = {'reference_sha256': hashlib.sha256(source).hexdigest(),
               'driver_sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest(), 'mutations': [], 'runs': []}
    print(f'reference sha256:{receipt["reference_sha256"]}', flush=True)
    with tempfile.TemporaryDirectory(prefix='locks-schedule-calibration-') as scratch:
        for control, original, replacement, fixture, selector, cases in MUTATIONS:
            script = ROOT / 'test' / fixture
            matches = source.count(original)
            mutation = {'control': control, 'source_matches': matches, 'fixture': fixture,
                        'fixture_sha256': hashlib.sha256(script.read_bytes()).hexdigest()}
            receipt['mutations'].append(mutation)
            if matches != 1:
                print(f'FAIL {control}: expected one mutation target, found {matches}', flush=True)
                continue

            # Always start from the untouched generated reference, so each copy removes only one control.
            candidate = Path(scratch) / control
            candidate.write_bytes(source.replace(original, replacement, 1))
            candidate.chmod(0o700)
            mutation['sha256'] = hashlib.sha256(candidate.read_bytes()).hexdigest()
            print(f'{control} sha256:{mutation["sha256"]}', flush=True)
            for case, diagnostic in cases:
                command = [sys.executable, str(script), selector, case]
                for executable, label, expected in ((REFERENCE, 'reference', None), (candidate, control, diagnostic)):
                    run = run_case(command, case, executable, label, expected)
                    receipt['runs'].append(run)
                    status = 'PASS' if run['matched'] else 'FAIL'
                    print(f'{status} {label} {case} exit={run["exit_code"]}', flush=True)

    passed = all(mutation['source_matches'] == 1 for mutation in receipt['mutations']) and all(
        run['matched'] for run in receipt['runs'])
    receipt['passed'] = passed
    evidence = Path(tempfile.mkdtemp(prefix='schedule-calibration-', dir='/work/artifacts')) / 'result.json'
    evidence.write_text(json.dumps(receipt, indent=2) + '\n')
    print(f'schedule calibration receipt: {evidence}', flush=True)
    return 0 if passed else 1


if __name__ == '__main__':
    raise SystemExit(main())
