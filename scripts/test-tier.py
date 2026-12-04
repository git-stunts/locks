#!/usr/bin/env python3
"""Run some of the complete tier's suites in the Docker worker, timing each one.

Usage: python3 scripts/test-tier.py SUITE...

Each SUITE is a suite file of the complete tier (make test-container), such as test/state-coherence.py; it
runs as the complete tier runs it, with the same recipe line. Every complete-tier suite not named gets one
`SKIP <suite> (complete tier only)` line before any suite runs, and every suite that runs gets one
`PASS <suite> <seconds> s` or `FAIL <suite> <seconds> s` line. All named suites run even after a failure;
the exit status is 1 when any failed and 2 for a usage error.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import sys
import time

GUARD = 'node scripts/require-docker.mjs'
COMPLETE = 'test-container'


def suite_file(line):
    """The file one recipe line runs (python3 <file> ... or bash <file> ...), or None for any other line."""
    words = line.split()
    return words[1] if len(words) > 1 and words[0] in ('python3', 'bash') else None


def complete_tier():
    """The complete tier's recipe lines, in order, keyed by the suite file each runs."""
    lines = subprocess.check_output(['make', '-s', '-n', COMPLETE], cwd=ROOT, text=True).splitlines()
    lines = [line for line in lines if line != GUARD]
    tier = {}
    for line in lines:
        file = suite_file(line)
        if file is None or file in tier:
            raise SystemExit(f'test-tier: {COMPLETE} line {line!r} does not run one suite file once')
        tier[file] = line
    return tier


def main(names):
    if not names:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    tier = complete_tier()
    unknown = [name for name in names if name not in tier]
    repeated = sorted({name for name in names if names.count(name) > 1})
    if unknown or repeated:
        for name in unknown:
            print(f'test-tier: {name} is not a suite of the complete tier ({COMPLETE})', file=sys.stderr)
        for name in repeated:
            print(f'test-tier: {name} is named more than once', file=sys.stderr)
        return 2
    chosen = set(names)
    skipped = [file for file in tier if file not in chosen]
    for file in skipped:
        print(f'SKIP {file} (complete tier only)', flush=True)
    failed = []
    began = time.monotonic()
    for file in names:
        start = time.monotonic()
        status = subprocess.run(['bash', '-c', tier[file]], cwd=ROOT, check=False).returncode
        elapsed = time.monotonic() - start
        if status:
            failed.append(file)
        print(f'{"FAIL" if status else "PASS"} {file} {elapsed:.1f} s', flush=True)
    total = time.monotonic() - began
    print(f'test-tier: {len(names)} suites in {total:.1f} s, {len(failed)} failed, {len(skipped)} skipped', flush=True)
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
