#!/usr/bin/env python3
"""Run the fast tier in the guarded Docker worker and keep a receipt bound to the tested commit.

Usage: python3 scripts/check-fast.py [--require-commit]

On the host. When the checkout is clean (no staged, unstaged or untracked nonignored change), a passing run writes
.test-results/check-fast/<commit>.json naming the commit, the FAST_TIER suites, the image and each suite's line.
A later run for the same clean commit and the same suites reuses that receipt instead of running again. A run on a
dirty checkout still runs the tier but writes no receipt, because no commit holds what it tested; with
--require-commit it refuses before running. Docker being unavailable or busy is a failure, never a pass.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
RECEIPTS = ROOT / '.test-results' / 'check-fast'
RESULT = re.compile(r'^(?:PASS|FAIL|SKIP) \S+ (?:[0-9]+\.[0-9] s|\(complete tier only\))$')


def git(*args):
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull)
    return subprocess.run(['git', *args], cwd=ROOT, env=env, check=True, capture_output=True, text=True).stdout


def fast_tier(makefile):
    declared = re.search(r'^FAST_TIER := (.+)$', makefile.read_text(), re.M)
    if not declared:
        raise SystemExit('check-fast: the Makefile declares no FAST_TIER')
    return declared.group(1).split()


def state():
    """The checked-out commit, and whether the checkout holds exactly that commit's files."""
    commit = git('rev-parse', '--verify', 'HEAD^{commit}').strip()
    clean = git('status', '--porcelain', '--untracked-files=all') == ''
    return commit, clean


def reusable(receipt, commit, clean, suites):
    """A receipt proves the fast tier only for the clean commit it names, with the same suites, after a pass."""
    return (clean and isinstance(receipt, dict) and receipt.get('commit') == commit and receipt.get('suites') == suites
            and receipt.get('exit_code') == 0)


def load(path):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return None


def main(argv):
    if argv not in ([], ['--require-commit']):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    suites = fast_tier(ROOT / 'Makefile')
    commit, clean = state()
    if not clean and argv:
        print('check-fast: the checkout has uncommitted or untracked changes; commit them first', file=sys.stderr)
        return 2
    receipt_path = RECEIPTS / f'{commit}.json'
    if reusable(load(receipt_path), commit, clean, suites):
        print(f'check-fast: passed for {commit} (receipt .test-results/check-fast/{commit}.json reused)')
        return 0
    began = time.monotonic()
    status = subprocess.run([sys.executable, 'scripts/docker-run.py', 'make', 'check-fast-container'], cwd=ROOT,
                            check=False).returncode
    wall = round(time.monotonic() - began, 1)
    if status:
        print(f'check-fast: FAILED (exit {status}); no receipt for {commit}', file=sys.stderr)
        return status
    after, still_clean = state()
    if not (clean and still_clean and after == commit):
        print(f'check-fast: passed, but the checkout was not exactly {commit} throughout; no receipt written')
        return 0
    isolation = load(ROOT / '.test-results' / 'isolation.json') or {}
    log = (ROOT / '.test-results' / 'latest.log').read_text(errors='replace').splitlines()
    receipt = {
        'commit': commit, 'suites': suites, 'exit_code': 0, 'wall_seconds': wall,
        'image': isolation.get('image'), 'source_archive_sha256': isolation.get('source_archive_sha256'),
        'docker_slot': os.environ.get('GIT_LOCKS_DOCKER_SLOT'), 'results': [line for line in log if RESULT.match(line)],
    }
    RECEIPTS.mkdir(parents=True, exist_ok=True)
    temporary = receipt_path.with_suffix('.tmp')
    temporary.write_text(json.dumps(receipt, indent=2) + '\n')
    temporary.replace(receipt_path)
    print(f'check-fast: passed for {commit} in {wall} s (receipt .test-results/check-fast/{commit}.json)')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
