"""The executable the suites drive (#68).

`LOCKS_TEST_CANDIDATE=<path>` names a candidate implementation, such as the Rust preview binary; unset or
empty, every suite drives `bin/git-locks` exactly as before. Suites that read the Bash script's text, such as
its generated header, keep reading `bin/git-locks` itself.
"""
import os
from pathlib import Path

REFERENCE = str(Path(__file__).resolve().parents[1] / 'bin/git-locks')
CANDIDATE = os.environ.get('LOCKS_TEST_CANDIDATE', '')
CLI = CANDIDATE or REFERENCE
