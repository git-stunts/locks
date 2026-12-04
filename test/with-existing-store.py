#!/usr/bin/env python3
"""An opt-in wrapper owns one existing store across directory changes."""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import shutil
import sys
import tempfile

CLI = ROOT / 'bin/git-locks'
GIT = shutil.which('git')


def git(store, *args):
    return subprocess.run([GIT, *args], cwd=store, text=True, capture_output=True, check=True).stdout


def refs(store):
    return git(store, 'for-each-ref', '--format=%(refname) %(objectname)')


def wrap(store, env, *command, cwd=None):
    return subprocess.run(
        [CLI, 'with', '--existing-store', store, '--job', 'bound', '--holder', 'fixture',
         '--sem', 'gpu*2', 'artifact', '--', *command],
        cwd=cwd or store, env=env, text=True, capture_output=True,
    )


def setup(base):
    store = base / 'locks.git'
    git(base, 'init', '--bare', '-q', str(store))
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env['GIT_LOCKS_STORE'] = str(store)
    subprocess.run([CLI, 'sem', 'create', 'gpu', '--capacity', '2'], cwd=store, env=env,
                   check=True, capture_output=True)
    return store, env


def successful_wrapper(base):
    store, env = setup(base)
    result = wrap(store, env, sys.executable, '-c', 'print("wrapped")')
    assert result.returncode == 0, result
    assert result.stdout == 'wrapped\n', result
    events = [json.loads(line)['event'] for line in result.stderr.splitlines()]
    assert events == ['acquired', 'claimed', 'released', 'released'], result


def refused_path_never_initializes_a_store(base):
    store, env = setup(base)
    missing = base / 'missing.git'
    before = refs(store)
    wrong_cwd = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")', cwd=base)
    wrong_path = wrap(missing, env, sys.executable, '-c', 'print("unexpected launch")', cwd=store)
    assert wrong_cwd.returncode == 2 and not wrong_cwd.stdout, wrong_cwd
    assert wrong_path.returncode == 2 and not wrong_path.stdout, wrong_path
    assert not missing.exists() and refs(store) == before


def changed_before_publication(base, replace):
    store, env = setup(base)
    moved = base / 'moved.git'
    shim = base / 'git'
    shim.write_text(f'#!{sys.executable}\n' + '''
import os
from pathlib import Path
import subprocess
import sys

args = sys.argv[1:]
store = Path(os.environ['TEST_STORE'])
moved = Path(os.environ['TEST_MOVED'])
git = os.environ['TEST_REAL_GIT']
if 'update-ref' in args and '--stdin' in args and not moved.exists():
    store.rename(moved)
    if os.environ['TEST_REPLACE'] == '1':
        subprocess.run([git, 'init', '--bare', '-q', str(store)], cwd=store.parent, check=True)
os.execv(git, [git, *args])
''')
    shim.chmod(0o700)
    env.update(PATH=str(base) + os.pathsep + env['PATH'], TEST_REAL_GIT=GIT,
               TEST_STORE=str(store), TEST_MOVED=str(moved), TEST_REPLACE=str(int(replace)))
    result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
    assert moved.is_dir(), result
    assert result.returncode == 125 and not result.stdout, result
    if replace:
        assert store.is_dir() and not refs(store), result
    else:
        assert not store.exists(), result
    listing_env = {**env, 'GIT_LOCKS_STORE': str(moved)}
    listing = subprocess.run([CLI, 'list'], cwd=moved, env=listing_env,
                             capture_output=True, text=True, check=True)
    assert not listing.stdout, listing
    assert 'changed' in result.stderr, result


def changed_during_wrapped_command(base):
    store, env = setup(base)
    moved = base / 'moved.git'
    script = '''from pathlib import Path
import subprocess
import sys

store = Path(sys.argv[1])
store.rename(sys.argv[2])
subprocess.run([sys.argv[3], 'init', '--bare', '-q', str(store)], cwd=store.parent, check=True)
'''
    result = wrap(store, env, sys.executable, '-c', script, str(store), str(moved), GIT)
    assert moved.is_dir() and store.is_dir(), result
    assert result.returncode == 125 and not refs(store), result
    assert 'changed' in result.stderr, result
    assert [json.loads(line)['event'] for line in result.stderr.splitlines()].count('released') == 2
    listing_env = {**env, 'GIT_LOCKS_STORE': str(moved)}
    listing = subprocess.run([CLI, 'list'], cwd=moved, env=listing_env,
                             capture_output=True, text=True, check=True)
    assert not listing.stdout, listing


def main():
    for name, case in (
        ('healthy', successful_wrapper),
        ('refused-initial-path', refused_path_never_initializes_a_store),
        ('moved', lambda base: changed_before_publication(base, False)),
        ('replaced', lambda base: changed_before_publication(base, True)),
        ('changed-during-command', changed_during_wrapped_command),
    ):
        with tempfile.TemporaryDirectory(prefix='locks-store-identity-') as directory:
            case(Path(directory))
        print(f'ok {name}')


if __name__ == '__main__':
    main()
