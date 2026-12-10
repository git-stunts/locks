"""The executable the suites drive (#68).

`LOCKS_TEST_CANDIDATE=<path>` names a candidate implementation, such as the Rust preview binary; unset or
empty, every suite drives `bin/git-locks` exactly as before. A relative path is resolved against the current
directory, and a candidate that is not an executable file stops the suite at once. Suites that read the Bash
script's text, such as its generated header, keep reading `bin/git-locks` itself.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Like every file under test/, refuse to run outside the isolated worker (test/docker-boundary.py).
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import os

REFERENCE = str(ROOT / 'bin/git-locks')
CANDIDATE = os.path.abspath(os.environ['LOCKS_TEST_CANDIDATE']) if os.environ.get('LOCKS_TEST_CANDIDATE') else ''
if CANDIDATE and not (os.path.isfile(CANDIDATE) and os.access(CANDIDATE, os.X_OK)):
    raise SystemExit(f'LOCKS_TEST_CANDIDATE is not an executable file: {CANDIDATE}')
CLI = CANDIDATE or REFERENCE


def common_with_help(actual, reference, *, candidate):
    """Map the exact D7 short help extension to the shared synopsis."""
    extended = reference.replace(' [--sem ', ' [--renew] [--sem ', 1)
    if candidate and actual == extended:
        return reference
    return actual
