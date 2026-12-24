#!/usr/bin/env python3
"""An opt-in wrapper owns one existing store across directory changes."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import json
import os
import shutil
import socket
import sys
import tempfile

CLI = ROOT / 'bin/git-locks'
GIT = shutil.which('git')


def git(store, *args):
    return subprocess.run([GIT, *args], cwd=store, text=True, capture_output=True, check=True).stdout


def refs(store):
    return git(store, 'for-each-ref', '--format=%(refname) %(objectname)')


def wrap(store, env, *command, cwd=None, options=()):
    return subprocess.run(
        [CLI, 'with', *options, '--existing-store', store, '--job', 'bound', '--holder', 'fixture',
         '--sem', 'gpu*2', 'artifact', '--', *command],
        cwd=cwd or store, env=env, text=True, capture_output=True, check=False,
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
    result = wrap(store, env, sys.executable, '-c', 'print("wrapped")',
                  options=('--existing-store', ''))
    assert result.returncode == 0, result
    assert result.stdout == 'wrapped\n', result
    events = [json.loads(line)['event'] for line in result.stderr.splitlines()]
    assert events == ['acquired', 'claimed', 'released', 'released'], result


def publication_during_layout_scan(base):
    probe = subprocess.run(['find', '-P', '.', '-prune', '-ignore_readdir_race'], cwd=base,
                           capture_output=True, check=False)
    if probe.returncode:
        print('skip native find interleaving: fallback traversal selected')
        return
    store, env = setup(base)
    oid = git(store, 'rev-parse', 'refs/locks/state').strip()
    # Interpose on the real traversal after it enumerates the prepared lock.
    # After commit the fixture.lock name is gone. Unlinking that exact name
    # forces a fresh lookup even when find cached its stat before the gate.
    real_find = shutil.which('find')
    shim = base / 'find'
    shim.write_text("""#!/bin/bash
args=()
for arg in "$@"; do
  if [[ "$arg" == -type ]]; then
    args+=( '(' '!' -name fixture.lock -o '(' -exec python3 -c 'import os; fd=int(os.environ["SCAN_FD"]); os.write(fd,b"S"); assert os.read(fd,1)==b"C"'  ';' -a -delete ')' ')' )
  fi
  args+=("$arg")
done
exec "$REAL_FIND" "${args[@]}"
""")
    shim.chmod(0o755)
    env.update(PATH=str(base) + os.pathsep + env['PATH'], REAL_FIND=real_find)
    with subprocess.Popen([GIT, 'update-ref', '--stdin'], cwd=store, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as txn:
        txn.stdin.write(f'start\ncreate refs/fixture {oid}\nprepare\n')
        txn.stdin.flush()
        assert txn.stdout.readline().strip() == 'start: ok'
        assert txn.stdout.readline().strip() == 'prepare: ok'
        controller, probe = socket.socketpair()
        with controller, probe, subprocess.Popen(
            [CLI, 'with', '--existing-store', store, '--job', 'bound', '--holder', 'fixture', 'artifact', '--', 'true'],
            cwd=store, env=dict(env, SCAN_FD=str(probe.fileno())), pass_fds=(probe.fileno(),),
            stderr=subprocess.PIPE, text=True,
        ) as worker:
            probe.close()
            try:
                assert controller.recv(1) == b'S', 'wrapper exited before scanning the prepared ref'
                txn.stdin.write('commit\n')
                txn.stdin.flush()
                assert txn.stdout.readline().strip() == 'commit: ok'
                controller.sendall(b'C')
            finally:
                controller.close()
            _, errors = worker.communicate()
            assert worker.returncode == 0, errors


def caller_environment_survives(base):
    store, env = setup(base)
    env.update(expected_store='production', existing_store='bound', use_existing='flag', with_option='option', caller_tmpdir='temp', caller_has_tmpdir='set', STORE_EXPECTED='production', supervisor_env='retained')
    command = [sys.executable, '-c', 'import os; print(os.environ["expected_store"], os.environ["existing_store"], os.environ["use_existing"], os.environ["with_option"], os.environ["caller_tmpdir"], os.environ["caller_has_tmpdir"], os.environ["STORE_EXPECTED"], os.environ["supervisor_env"])']
    ordinary = subprocess.run([CLI, 'with', '--job', 'ordinary', '--holder', 'fixture', 'artifact', '--', *command],
                              cwd=store, env=env, text=True, capture_output=True, check=False)
    for result in (ordinary, wrap(store, env, *command)):
        assert result.returncode == 0 and result.stdout == 'production bound flag option temp set production retained\n', result


def refused_path_never_initializes_a_store(base):
    store, env = setup(base)
    missing = base / 'missing.git'
    before = refs(store)
    wrong_cwd = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")', cwd=base)
    wrong_path = wrap(missing, env, sys.executable, '-c', 'print("unexpected launch")', cwd=store)
    assert wrong_cwd.returncode == 2 and not wrong_cwd.stdout, wrong_cwd
    assert wrong_path.returncode == 2 and not wrong_path.stdout, wrong_path
    assert not missing.exists() and refs(store) == before
    ordinary = base / 'ordinary'
    ordinary.mkdir()
    result = wrap(ordinary, env, 'true')
    assert result.returncode == 2 and 'requires an existing bare repository' in result.stderr, result
    assert not list(ordinary.iterdir()), result


def refused_redirected_refs(base):
    store, env = setup(base)
    before = refs(store)
    original = store / 'refs/locks'
    target = store / 'redirected'
    original.rename(target)
    original.symlink_to(target, target_is_directory=True)
    result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
    assert result.returncode == 2 and not result.stdout and refs(store) == before, result
    assert 'symbolic links' in result.stderr, result


def refused_ref_storage(base):
    """Git writes a reftable store, and one a URI names, by a path the binding does not control."""
    store, env = setup(base)
    other = base / 'other.git'
    shutil.copytree(store, other)
    before = tree(other)
    for value in ('reftable', f'files://{other}'):
        git(store, 'config', '--file', 'config', 'extensions.refStorage', value)
        result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
        assert result.returncode == 2 and not result.stdout, result
        assert 'ref storage' in result.stderr and tree(other) == before, result
    git(store, 'config', '--file', 'config', 'extensions.refStorage', 'files')
    assert wrap(store, env, 'true').returncode == 0
    git(store, 'config', '--file', 'config', '--unset', 'extensions.refStorage')
    git(store, 'config', '--file', 'config', 'extensions.objectStorage', f'files://{other}')
    result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
    assert result.returncode == 2 and not result.stdout and 'object storage' in result.stderr, result
    git(store, 'config', '--file', 'config', '--unset', 'extensions.objectStorage')
    (store / 'reftable').mkdir()
    result = wrap(store, env, 'true')
    assert result.returncode == 2 and 'ref storage' in result.stderr, result


def packed_store_checks(base):
    store, env = setup(base)
    git(store, 'repack', '-ad')
    pack_dir = store / 'objects/pack'
    assert list(pack_dir.glob('*.pack')) and list(pack_dir.glob('*.idx'))
    assert wrap(store, env, sys.executable, '-c', 'pass').returncode == 0
    before = refs(store)
    env['SHELLOPTS'] = 'noglob'
    for suffix in ('pack', 'idx'):
        entry = pack_dir / f'fixture.{suffix}'
        entry.symlink_to(base / 'absent')
        result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
        assert result.returncode == 2 and not result.stdout and refs(store) == before, result
        assert 'symbolic links' in result.stderr, result
        entry.unlink()


def fallback_layout_scan(base):
    store, env = setup(base)
    shim = base / 'find'
    shim.write_text('#!/bin/sh\nexit 1\n')
    shim.chmod(0o755)
    env.update(PATH=str(base) + os.pathsep + env['PATH'], SHELLOPTS='noglob')
    assert wrap(store, env, 'true').returncode == 0
    (store / 'objects/pack/.hidden-link').symlink_to(base / 'absent')
    result = wrap(store, env, 'true')
    assert result.returncode == 2 and 'symbolic links' in result.stderr, result


def fallback_directory_disappears(base):
    directory = base / 'transient'
    directory.mkdir()
    # The DEBUG trap removes the empty directory after classification and
    # immediately before the real scanner checks its access permissions.
    script = """
        source "$1"
        store_error() { exit 2; }
        fixture_dir="$2"
        set -T
        trap 'if [[ ${FUNCNAME[0]-} == bound_store_check_entries && $BASH_COMMAND == *"-r "* && -d $fixture_dir ]]; then rmdir "$fixture_dir"; fi' DEBUG
        bound_store_check_entries "$2"
    """
    result = subprocess.run(['bash', '-c', script, 'fixture', str(ROOT / 'lib/040-the-store.sh'), str(directory)], check=False)
    assert result.returncode == 0 and not directory.exists(), result


def linked_worktree_config(base):
    store, env = setup(base)
    git(store, 'config', 'extensions.worktreeConfig', 'true')
    before = refs(store)
    config = base / 'worktree-config'
    config.write_text('[fixture]\n    marker = present\n')
    (store / 'config.worktree').symlink_to(config)
    result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
    assert result.returncode == 2 and not result.stdout and refs(store) == before, result
    assert 'symbolic links' in result.stderr, result


def refused_redirected_reflog(base):
    store, env = setup(base)
    before = refs(store)
    target = base / 'external-logs'
    target.mkdir()
    state_log = target / 'state'
    state_log.touch()
    ref_logs = store / 'logs' / 'refs'
    ref_logs.mkdir(parents=True)
    (ref_logs / 'locks').symlink_to(target, target_is_directory=True)
    result = wrap(store, env, sys.executable, '-c', 'print("unexpected launch")')
    assert result.returncode == 2 and not result.stdout and refs(store) == before, result
    assert 'symbolic links' in result.stderr and state_log.read_bytes() == b'', result


def assert_no_grant(store, env):
    listing_env = {**env, 'GIT_LOCKS_STORE': str(store), 'TMPDIR': '/tmp'}
    for args in (('list',), ('sem', 'show', 'gpu')):
        result = subprocess.run([CLI, *args], cwd=store, env=listing_env,
                                capture_output=True, text=True, check=False)
        assert result.returncode == 0, result
        if args[0] == 'list':
            assert not result.stdout, result
        else:
            assert json.loads(result.stdout)['live'] == 0, result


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
    assert_no_grant(moved, env)
    assert 'changed' in result.stderr, result
    assert result.stderr.count('"with-failed"') == 1, result


def tree(store):
    """Every file of a repository with its bytes: any stray write shows."""
    return {str(path.relative_to(store)): path.read_bytes() for path in store.rglob('*') if path.is_file()}


def replaced_during_prepared_update(base, phase, end):
    """Swap in another repository between Git's prepare and its commit or abort."""
    store, env = setup(base)
    moved, other = base / 'moved.git', base / 'other.git'
    shutil.copytree(store, other)
    # The replacement has a live update of its own under the names ours uses.
    (other / 'refs/locks/state.lock').write_text('another client\n')
    before = tree(other)
    shim = base / 'git'
    shim.write_text(f'#!{sys.executable}\n' + '''
import os
from pathlib import Path
import subprocess
import sys

args = sys.argv[1:]
git = os.environ['TEST_REAL_GIT']
store, moved, other = (Path(os.environ[name]) for name in ('TEST_STORE', 'TEST_MOVED', 'TEST_OTHER'))
launched = Path(os.environ['TEST_LAUNCHED'])
due = launched.exists() or os.environ['TEST_PHASE'] == 'admission'
if 'update-ref' not in args or '--stdin' not in args or moved.exists() or not due:
    os.execv(git, [git, *args])
# A swap inside Git's own lookup of its working directory cannot be timed from
# here, so require the name that leaves Git no pathname to look up.
assert '--git-dir=/proc/self/cwd' in args, args
steps = [line for line in sys.stdin.read().splitlines() if line not in ('start', 'prepare', 'commit')]
with subprocess.Popen([git, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as transaction:
    transaction.stdin.write('\\n'.join(['start', *steps, 'prepare', '']))
    transaction.stdin.flush()
    assert transaction.stdout.readline() == 'start: ok\\n'
    assert transaction.stdout.readline() == 'prepare: ok\\n'
    store.rename(moved)
    other.rename(store)
    transaction.stdin.write(os.environ['TEST_END'] + '\\n')
    transaction.stdin.close()
    transaction.stdout.read()
if os.environ['TEST_END'] == 'abort':
    sys.exit('fatal: fixture rolled the transaction back')
sys.exit(transaction.returncode)
''')
    shim.chmod(0o700)
    launched = base / 'launched'
    env.update(PATH=str(base) + os.pathsep + env['PATH'], TEST_REAL_GIT=GIT, TEST_STORE=str(store),
               TEST_MOVED=str(moved), TEST_OTHER=str(other), TEST_PHASE=phase, TEST_END=end,
               TEST_LAUNCHED=str(launched))
    result = wrap(store, env, sys.executable, '-c', 'import pathlib, sys; pathlib.Path(sys.argv[1]).touch()',
                  str(launched))
    assert moved.is_dir(), result
    assert launched.exists() == (phase == 'cleanup'), result
    assert result.returncode != 0, result
    after = tree(store)
    assert after == before, (sorted(set(after) ^ set(before)), result)
    assert not list(moved.rglob('*.lock')), result
    if (phase, end) == ('cleanup', 'abort'):
        # A release that Git rolled back is reported, and the lease then expires.
        assert '"reason":"cleanup"' in result.stderr, result
    else:
        assert_no_grant(moved, env)


def changed_during_wrapped_command(base):
    store, env = setup(base)
    scratch = store / 'nested-tmp'
    scratch.mkdir()
    env['TMPDIR'] = str(scratch)
    moved = base / 'moved.git'
    script = '''from pathlib import Path
import os
import subprocess
import sys

store = Path(sys.argv[1])
assert os.environ['TMPDIR'] == str(store / 'nested-tmp')
store.rename(sys.argv[2])
subprocess.run([sys.argv[3], 'init', '--bare', '-q', str(store)], cwd=store.parent, check=True)
'''
    result = wrap(store, env, sys.executable, '-c', script, str(store), str(moved), GIT)
    assert moved.is_dir() and store.is_dir(), result
    assert result.returncode == 125 and not refs(store), result
    assert 'changed' in result.stderr, result
    assert [json.loads(line)['event'] for line in result.stderr.splitlines()].count('released') == 2
    assert_no_grant(moved, env)


def main():
    for name, case in (
        ('healthy', successful_wrapper),
        ('concurrent-publication', publication_during_layout_scan),
        ('caller-environment', caller_environment_survives),
        ('refused-ref-storage', refused_ref_storage),
        ('packed-store', packed_store_checks),
        ('fallback-layout', fallback_layout_scan),
        ('fallback-directory-disappears', fallback_directory_disappears),
        ('linked-worktree-config', linked_worktree_config),
        ('refused-initial-path', refused_path_never_initializes_a_store),
        ('refused-redirected-refs', refused_redirected_refs),
        ('refused-redirected-reflog', refused_redirected_reflog),
        ('moved', lambda base: changed_before_publication(base, False)),
        ('replaced', lambda base: changed_before_publication(base, True)),
        ('replaced-while-admission-commits', lambda base: replaced_during_prepared_update(base, 'admission', 'commit')),
        ('replaced-while-admission-aborts', lambda base: replaced_during_prepared_update(base, 'admission', 'abort')),
        ('replaced-while-cleanup-commits', lambda base: replaced_during_prepared_update(base, 'cleanup', 'commit')),
        ('replaced-while-cleanup-aborts', lambda base: replaced_during_prepared_update(base, 'cleanup', 'abort')),
        ('changed-during-command', changed_during_wrapped_command),
    ):
        with tempfile.TemporaryDirectory(prefix='locks-store-identity-') as directory:
            case(Path(directory))
        print(f'ok {name}')


if __name__ == '__main__':
    main()
