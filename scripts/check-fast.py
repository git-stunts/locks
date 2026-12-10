#!/usr/bin/env python3
"""Run the fast tier in the guarded Docker worker and keep a receipt bound to the tested commit.

Usage: python3 scripts/check-fast.py [--require-commit]

On the host. When the checkout is clean (no staged, unstaged or untracked nonignored change), a passing run writes
.test-results/check-fast/<commit>.json naming the commit, the FAST_TIER suites, the test-tier total line,
the image and each suite's line.
A later run for the same clean commit and the same suites reuses that receipt instead of running again. A run on a
dirty checkout still runs the tier but writes no receipt, because no commit holds what it tested; with
--require-commit it refuses before running, and fails if the checkout changed during the run. A pass whose runner
receipts do not show this fast-tier run fails with no receipt. Docker being unavailable or busy is a failure, never
a pass.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RECEIPTS = ROOT / '.test-results' / 'check-fast'
RESULT = re.compile(r'^(?:PASS|FAIL|SKIP) \S+ (?:[0-9]+\.[0-9] s|\(complete tier only\))$')
SUMMARY = re.compile(r'^test-tier: [0-9]+ suites in [0-9]+\.[0-9] s, 0 failed, [0-9]+ skipped$')
COMMAND = ['make', 'check-fast-container']


def git(*args):
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull)
    return subprocess.run(['git', *args], cwd=ROOT, env=env, check=True, capture_output=True, text=True).stdout


def fast_tier(makefile):
    declared = re.search(r'^FAST_TIER := (.+)$', makefile.read_text(), re.MULTILINE)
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
            and receipt.get('exit_code') == 0 and isinstance(receipt.get('summary'), str)
            and SUMMARY.match(receipt['summary']) is not None)


def settle(require_commit, commit, clean, after, still_clean):
    """After a passing run: (write a receipt?, exit status).

    A receipt needs the same clean commit before and after the run. Without one, a plain run still passed, but
    --require-commit (make push-verified, which pushes next) fails so that an untested commit is never pushed.
    """
    if clean and still_clean and after == commit:
        return True, 0
    return False, 1 if require_commit else 0


def load(path):
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError):
        return None


def run_fast():
    """Read only the invocation-owned evidence copied by the runner under its checkout lock."""
    with tempfile.TemporaryFile(mode='w+t', encoding='utf-8', errors='replace') as evidence:
        fd = evidence.fileno()
        env = dict(os.environ, GIT_LOCKS_FAST_EVIDENCE_FD=str(fd))
        began = time.monotonic()
        status = subprocess.run([sys.executable, 'scripts/docker-run.py', *COMMAND], cwd=ROOT, check=False,
                                env=env, pass_fds=(fd,)).returncode
        wall = round(time.monotonic() - began, 1)
        if status:
            return status, wall, {}, []
        evidence.seek(0)
        try:
            isolation = json.loads(evidence.readline())
        except ValueError:
            return status, wall, {}, []
        return status, wall, isolation, evidence.read().splitlines()


def write_receipt(path, receipt):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=path.parent, prefix='.check-fast-') as directory:
        temporary = Path(directory) / 'receipt.json'
        temporary.write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
        temporary.replace(path)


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
    previous = load(receipt_path)
    if reusable(previous, commit, clean, suites):
        print(f'check-fast: passed for {commit}: {previous.get("summary")} '
              f'(receipt .test-results/check-fast/{commit}.json reused)')
        return 0
    status, wall, isolation, log = run_fast()
    if status:
        print(f'check-fast: FAILED (exit {status}); no receipt for {commit}', file=sys.stderr)
        return status
    after, still_clean = state()
    write, status = settle(bool(argv), commit, clean, after, still_clean)
    if not write:
        print(f'check-fast: the suites passed, but the checkout was not exactly {commit} throughout; '
              'no receipt written', file=sys.stderr if status else sys.stdout)
        return status
    summary = [line for line in log if SUMMARY.match(line)]
    if not isinstance(isolation, dict) or isolation.get('command') != COMMAND or len(summary) != 1:
        print("check-fast: the suites passed, but this run's receipts are missing or belong to another run; "
              f'no receipt for {commit}', file=sys.stderr)
        return 1
    receipt = {
        'commit': commit, 'suites': suites, 'exit_code': 0, 'wall_seconds': wall, 'summary': summary[0],
        'image': isolation.get('image'), 'source_archive_sha256': isolation.get('source_archive_sha256'),
        'docker_slot': os.environ.get('GIT_LOCKS_DOCKER_SLOT'), 'results': [line for line in log if RESULT.match(line)],
    }
    write_receipt(receipt_path, receipt)
    print(f'check-fast: passed for {commit} in {wall} s: {summary[0]} (receipt .test-results/check-fast/{commit}.json)')
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
