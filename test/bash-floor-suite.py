#!/usr/bin/env python3
"""Run the full suite, or one of its shards, with the production CLI selected through real Bash 4.4."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import os
import re
import shlex
import shutil
import signal
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--bash44', required=True, type=Path)
parser.add_argument('--target', default='test-container', help='test-container or one shard of its TEST_SHARDS')
args = parser.parse_args()
assert re.fullmatch(r'test-container|test-shard-[0-9]+', args.target), f'not a suite target: {args.target!r}'
interpreter = args.bash44.resolve()
version = subprocess.check_output([str(interpreter), '-c', 'printf "%s" "$BASH_VERSION"'])
assert version.startswith(b'4.4.'), version
native = shutil.which('bash')
assert native, 'test-tool Bash missing'

with tempfile.TemporaryDirectory(prefix='locks-bash-selector-') as scratch:
    directory = Path(scratch)
    trace = directory / 'invocations'
    selector = directory / 'bash'
    # The benchmark harness needs Bash 5's EPOCHREALTIME. Select the old
    # interpreter only for the real CLI entry; leave test/build tools intact.
    # A Python launcher initializes sys.stdin and crashes on a directory fd
    # before the CLI can report its own read error. This shell wrapper leaves
    # stdin untouched, including deliberately invalid descriptors in tests.
    selector.write_text('#!/bin/sh\n'
                        f'target={shlex.quote(str(ROOT / "bin/git-locks"))}\n'
                        f'old={shlex.quote(str(interpreter))}\n'
                        f'native={shlex.quote(native)}\n'
                        'selected=$native\n'
                        'if [ "$#" -gt 0 ] && [ "$(realpath -- "$1" 2>/dev/null)" = "$target" ]; then\n'
                        f'    printf 1 >> {shlex.quote(str(trace))} || exit 2\n'
                        '    selected=$old\n'
                        'fi\n'
                        'exec "$selected" "$@"\n')
    selector.chmod(0o700)
    env = dict(os.environ, PATH=str(directory) + os.pathsep + os.environ['PATH'],
               GIT_LOCKS_TEST_WRAPPER_BASH=str(interpreter))
    process = subprocess.Popen(['make', args.target], cwd=ROOT, env=env, start_new_session=True)
    try:
        code = process.wait()  # no deadline; the CI job's timeout bounds a hang
        assert code == 0, f'make {args.target} exited {code}'
        count = trace.stat().st_size
        assert count > 0, f'make {args.target} never selected the minimum-version CLI'
        print(f'Bash 4.4 production CLI invocations in make {args.target}: {count}', flush=True)
    finally:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()
