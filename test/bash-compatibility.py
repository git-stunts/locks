#!/usr/bin/env python3
"""Exercise the actual unsupported and minimum-supported Bash interpreters."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import json
import os
import re
import signal
import tempfile

import jsonschema

REFUSAL = {'event': 'error', 'reason': 'usage', 'detail': 'Bash 4.4 or newer is required'}
# The control run in scripts/bash-compatibility.py looks for this marker to
# prove that the refusal check fails against a CLI without the 4.4 floor.
MISSING = 'UNSUPPORTED BASH NOT REFUSED'

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--bash43', required=True, type=Path)
parser.add_argument('--bash44', required=True, type=Path)
parser.add_argument('--cli', type=Path, default=ROOT / 'bin/git-locks')
args = parser.parse_args()
validator = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
checks = 0


def dispatched_commands():
    """Every command word the CLI entry point dispatches, read from its source."""
    source = (ROOT / 'lib/990-main.sh').read_text()
    body = source[source.index('\nmain() {'):]
    body = body[:body.index('\n  esac\n')]
    words = set()
    for arm in re.findall(r'^ {4}([A-Za-z0-9|\- ]+)\)', body, re.MULTILINE):
        words.update(word.strip() for word in arm.split('|'))
    assert {'help', 'claim', 'doctor', 'with', 'sem'} <= words, words
    return words


def launch(binary, env, command, data):
    # No deadline: the CI job's timeout bounds a hang; the result is decided
    # by exit status and output only.
    process = subprocess.Popen([str(binary), str(args.cli), *command], env=env, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        stdout, stderr = process.communicate(data)
    finally:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()
    return process.returncode, stdout, stderr


def run(binary, env, command, expected, data=None, child_output=False):
    global checks
    code, stdout, stderr = launch(binary, env, command, data)
    assert code == expected, (command, code, stdout, stderr)
    records = []
    for stream in ([stderr] if child_output else [stdout, stderr]):
        for line in stream.splitlines():
            record = json.loads(line)
            validator.validate(record)
            records.append(record)
    checks += 1
    print(f'PASS {binary.name}: {command[0] if command else "(no command)"} ({expected})', flush=True)
    return records, stdout, stderr


def refuse(binary, env, command, base):
    global checks
    code, stdout, stderr = launch(binary, env, command, b'job: a\n')
    lines = stderr.splitlines()
    refused = code == 2 and not stdout and len(lines) == 1
    if refused:
        record = json.loads(lines[0])
        validator.validate(record)
        refused = record == REFUSAL
    if not refused:
        raise AssertionError(f'{MISSING}: {command!r} exited {code}; stdout={stdout!r} stderr={stderr!r}')
    # Nothing may run after the refusal: no store resolution or creation, no child.
    assert not (base / 'unsupported.git').exists(), (command, 'store created')
    assert not (base / 'child').exists(), (command, 'wrapped child ran')
    checks += 1
    print(f'PASS {binary.name}: refused {command!r}', flush=True)


with tempfile.TemporaryDirectory(prefix='locks-bash-floor-') as scratch:
    base = Path(scratch)
    env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_')}
    env.update(TMPDIR=str(base), GIT_LOCKS_STORE=str(base / 'unsupported.git'))
    for binary, version in ((args.bash43, b'4.3.'), (args.bash44, b'4.4.')):
        actual = subprocess.check_output([str(binary), '-c', 'printf "%s" "$BASH_VERSION"'])
        assert actual.startswith(version), (binary, actual)
    # Reject before store initialization, parsing, wrapped-child execution, or
    # Bash's empty-array expansion can turn an unsupported runtime into exit 1.
    # help comes first: under a floor below 4.4 it exits 0 instead of 2.
    realistic = [
        ['help'], [],
        ['claim', '--job', 'a', '--holder', 'alice', 'src/'], ['list', '--no-init'], ['check', 'src/a'],
        ['show', '--job', 'a'], ['release', '--job', 'a'], ['doctor'], ['batch'], ['claim', '--help'],
        ['with', '--job', 'a', '--holder', 'alice', 'src/', '--', 'touch', str(base / 'child')],
        ['no-such-command'],
    ]
    refused = {command[0] for command in realistic if command}
    # Every dispatched command, including the ones that never touch a store.
    commands = realistic + [[word] for word in sorted(dispatched_commands() - refused)]
    for command in commands:
        refuse(args.bash43, env, command, base)
    assert dispatched_commands() <= {command[0] for command in commands if command}
    env['GIT_LOCKS_STORE'] = str(base / 'supported.git')
    bash = args.bash44
    records, _, _ = run(bash, env, ['claim', '--job', 'a', '--holder', 'alice', 'src/'], 0)
    acquisition = records[0]['acquisition']
    run(bash, env, ['check', 'src/a'], 1)
    run(bash, env, ['claim', '--job', 'other', '--holder', 'bob', 'src/a'], 1)
    run(bash, env, ['extend', '--job', 'a', '--acquisition', acquisition, '--ttl', '60'], 0)
    run(bash, env, ['release', '--job', 'a', '--acquisition', acquisition], 0)
    run(bash, env, ['check', 'src/a'], 0)
    run(bash, env, ['batch'], 0, b'job: batch\nholder: alice\npaths:\nsrc/a\n')
    run(bash, env, ['release', '--job', 'batch'], 0)
    run(bash, env, ['sem', 'create', 'worker', '--capacity', '1'], 0)
    run(bash, env, ['sem', 'acquire', 'worker', '--job', 'slot', '--holder', 'alice'], 0)
    run(bash, env, ['sem', 'acquire', 'worker', '--job', 'blocked', '--holder', 'bob'], 1)
    run(bash, env, ['sem', 'release', 'worker', '--job', 'slot'], 0)
    run(bash, env, ['sem', 'delete', 'worker'], 0)
    records, stdout, _ = run(bash, env, ['with', '--job', 'wrapped', '--holder', 'alice', 'src/',
                                         '--', 'printf', 'child'], 0, child_output=True)
    assert stdout == b'child' and [r['event'] for r in records] == ['claimed', 'released']
    run(bash, env, ['check', 'src/a'], 0)
    run(bash, env, ['help'], 0)
    records, _, _ = run(bash, env, ['doctor'], 0)
    assert records[-1]['healthy'] is True

print(f'Bash compatibility: {checks} passed', flush=True)
