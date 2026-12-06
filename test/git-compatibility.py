#!/usr/bin/env python3
"""Run every Git plumbing operation git-locks uses against one real Git binary.

Each of the 12 command families in docs/native-library-audit.md is invoked with
the exact options lib/ passes, against a fresh fixture, and judged by the
contract git-locks relies on (exit status and output), not by a version string.
The CLI is then driven through the scenarios the minimum must support. The
caller states which families the binary must reject; any other outcome fails.
No wall clock: no deadlines, sleeps or elapsed-time assertions.
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import argparse
import hashlib
import json
import os
import tempfile

import jsonschema

FAMILIES = ('rev-parse', 'config', 'init', 'for-each-ref', 'symbolic-ref', 'cat-file', 'hash-object',
            'ls-tree', 'read-tree', 'update-index', 'write-tree', 'update-ref')
# Not a command family: store_git exports GIT_CONFIG_GLOBAL=/dev/null so that
# a caller's global configuration cannot steer store plumbing.
ENVIRONMENT = 'environment'
SCENARIOS = ('files-backend store', 'packed root ref', 'symbolic root refused', 'literal glob paths',
             'sha256 subject with sha1 store')

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--git', required=True, type=Path, help='directory holding the git binary under test')
parser.add_argument('--reject', default='', help='comma-separated families this binary must reject; empty for a supported binary')
parser.add_argument('--receipt', type=Path, help='write the JSON results here')
args = parser.parse_args()
GIT = str((args.git / 'git').resolve())
from candidate import CLI  # bin/git-locks, or LOCKS_TEST_CANDIDATE

VALIDATOR = jsonschema.Draft202012Validator(json.loads((ROOT / 'schema/git-locks.schema.json').read_text()))
expected_rejections = {name for name in args.reject.split(',') if name}
assert expected_rejections <= set(FAMILIES) | {ENVIRONMENT}, expected_rejections


def clean_env(home):
    """The isolation store_git applies, with HOME pointing into the fixture."""
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(HOME=str(home), GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null', GIT_NO_REPLACE_OBJECTS='1',
               GIT_NO_LAZY_FETCH='1', GIT_ALLOW_PROTOCOL='', GIT_TERMINAL_PROMPT='0',
               PATH=str(args.git.resolve()) + os.pathsep + os.environ['PATH'])
    return env


def run(argv, env, cwd=None, data=b''):
    # No timeout: the CI job bounds a hang; the result is exit status and output.
    return subprocess.run(argv, env=env, cwd=cwd, input=data, capture_output=True, check=False)


def blob_id(data):
    return hashlib.sha1(b'blob %d\0' % len(data) + data).hexdigest()


class Probe:
    """Collects one family's checks; a family is accepted only if all pass."""

    def __init__(self, family):
        self.family = family
        self.checks = []

    def check(self, label, result, ok):
        self.checks.append({'check': label, 'argv': [str(part) for part in result.args[1:]], 'exit': result.returncode,
                            'stderr': result.stderr.decode(errors='replace').strip()[:400], 'ok': bool(ok)})
        return result

    @property
    def accepted(self):
        return bool(self.checks) and all(check['ok'] for check in self.checks)


def store_cmd(store, *words):
    return [GIT, '-c', 'core.hooksPath=/dev/null', '-c', 'core.fsmonitor=false', f'--git-dir={store}', *words]


def fixture_store(base, env):
    store = base / 'store.git'
    result = run([GIT, 'init', '-q', '--bare', str(store)], env)
    assert result.returncode == 0, result
    return store


def fixture(argv, env, data=b'', cwd=None):
    result = run(argv, env, cwd=cwd, data=data)
    assert result.returncode == 0, result
    return result.stdout.decode().strip()


def probe_families(base):
    env = clean_env(base / 'home')
    (base / 'home').mkdir()
    store = fixture_store(base, env)
    probes = {family: Probe(family) for family in (*FAMILIES, ENVIRONMENT)}
    data = b'record body\n'
    blob = fixture([GIT, f'--git-dir={store}', 'hash-object', '-w', '--stdin'], env, data)
    tree = fixture([GIT, f'--git-dir={store}', 'mktree'], env, f'100644 blob {blob}\tx.md\n'.encode())

    # rev-parse: subject discovery, store validation and the doctor hook path.
    subject = base / 'subject'
    fixture([GIT, 'init', '-q', str(subject)], env)
    (subject / 'nested').mkdir()
    p = probes['rev-parse']
    r = run([GIT, 'rev-parse', '--path-format=absolute', '--git-common-dir'], env, cwd=subject / 'nested')
    p.check('common dir', r, r.returncode == 0 and r.stdout.decode().strip() == str((subject / '.git').resolve()))
    r = run(store_cmd(store, 'rev-parse', '--is-bare-repository'), env)
    p.check('is bare', r, r.returncode == 0 and r.stdout == b'true\n')
    r = run([GIT, f'--git-dir={store}', 'rev-parse', '--path-format=absolute', '--git-path', 'hooks'], env)
    p.check('hook path', r, r.returncode == 0 and r.stdout.decode().strip() == str(store.resolve() / 'hooks'))

    # config: the store selector and the doctor's hook-path read.
    p = probes['config']
    fixture([GIT, 'config', 'locks.store', 'shared/store.git'], env, cwd=subject)
    r = run([GIT, 'config', '--get', 'locks.store'], env, cwd=subject)
    p.check('selector', r, r.returncode == 0 and r.stdout == b'shared/store.git\n')
    r = run([GIT, 'config', '--get', 'locks.absent'], env, cwd=subject)
    p.check('missing selector', r, r.returncode == 1 and r.stdout == b'')
    fixture([GIT, f'--git-dir={store}', 'config', 'core.hooksPath', '~/hooks'], env)
    r = run([GIT, f'--git-dir={store}', 'config', '--path', '--get', 'core.hooksPath'], env)
    p.check('hook path', r, r.returncode == 0 and r.stdout.decode().strip() == str(base / 'home' / 'hooks'))
    fixture([GIT, f'--git-dir={store}', 'config', '--unset', 'core.hooksPath'], env)

    # init: the private store bootstrap.
    p = probes['init']
    created = base / 'created.git'
    r = run([GIT, '-c', 'core.hooksPath=/dev/null', '-c', 'core.fsmonitor=false', 'init', '-q', '--bare',
             '--object-format=sha1', '--template=', str(created)], env)
    fmt = run([GIT, f'--git-dir={created}', 'config', '--get', 'extensions.objectformat'], env)
    p.check('bootstrap', r, r.returncode == 0 and (created / 'HEAD').is_file() and fmt.stdout.strip() in (b'', b'sha1')
            and not (created / 'description').exists())

    # hash-object: path hashes (single and batched) and record writes.
    p = probes['hash-object']
    r = run(store_cmd(store, 'hash-object', '--stdin'), env, data=b'a[1]*.md')
    p.check('path hash', r, r.returncode == 0 and r.stdout.decode().strip() == blob_id(b'a[1]*.md'))
    paths = base / 'paths'
    paths.mkdir()
    (paths / '0').write_bytes(b'docs/?.md')
    (paths / '1').write_bytes(b'line\r\n')
    (paths / '.gitattributes').write_bytes(b'* text eol=crlf filter=nope\n')
    r = run(store_cmd(store, '-C', str(paths), 'hash-object', '--no-filters', '--stdin-paths'), env, data=b'0\n1\n')
    p.check('batched path hashes without filters', r,
            r.returncode == 0 and r.stdout.decode().split() == [blob_id(b'docs/?.md'), blob_id(b'line\r\n')])
    r = run(store_cmd(store, 'hash-object', '-w', '--stdin'), env, data=b'another record\n')
    written = r.stdout.decode().strip()
    p.check('record write', r, r.returncode == 0 and written == blob_id(b'another record\n')
            and run([GIT, f'--git-dir={store}', 'cat-file', '-e', written], env).returncode == 0)

    # cat-file: kind check and the batched record read.
    p = probes['cat-file']
    r = run(store_cmd(store, 'cat-file', '-t', blob), env)
    p.check('kind', r, r.returncode == 0 and r.stdout == b'blob\n')
    r = run(store_cmd(store, 'cat-file', '--batch'), env, data=f'{blob}\n{"0" * 40}\n'.encode())
    p.check('batch', r, r.returncode == 0
            and r.stdout == f'{blob} blob {len(data)}\n'.encode() + data + b'\n' + f'{"0" * 40} missing\n'.encode())

    # ls-tree: logical state enumeration.
    p = probes['ls-tree']
    r = run(store_cmd(store, 'ls-tree', '-r', tree), env)
    p.check('enumerate', r, r.returncode == 0 and r.stdout == f'100644 blob {blob}\tx.md\n'.encode())

    # read-tree, update-index, write-tree: the candidate root in a private index.
    index_env = dict(env, GIT_INDEX_FILE=str(base / 'private-index'))
    r = run(store_cmd(store, 'read-tree', tree), index_env)
    probes['read-tree'].check('existing root', r, r.returncode == 0)
    edits = f'100644 {blob}\tdocs/a[1]*.md\n0 {"0" * 40}\tx.md\n'.encode()
    r = run(store_cmd(store, 'update-index', '--index-info'), index_env, data=edits)
    probes['update-index'].check('upsert and delete', r, r.returncode == 0)
    r = run(store_cmd(store, 'write-tree'), index_env)
    next_tree = r.stdout.decode().strip()
    listing = run([GIT, f'--git-dir={store}', 'ls-tree', '-r', next_tree], env).stdout
    probes['write-tree'].check('emit root', r, r.returncode == 0 and listing == f'100644 blob {blob}\tdocs/a[1]*.md\n'.encode())
    r = run(store_cmd(store, 'read-tree', '--empty'), index_env)
    probes['read-tree'].check('empty root', r, r.returncode == 0)
    r = run(store_cmd(store, 'write-tree'), index_env)
    probes['write-tree'].check('empty tree', r, r.returncode == 0 and r.stdout.decode().strip() == '4b825dc642cb6eb9a060e54bf8d69288fbee4904')

    # update-ref: create, compare-and-swap, a refused stale swap, a packed root,
    # and the offline migration's create plus conditional deletes.
    p = probes['update-ref']
    publish = store_cmd(store, '-c', 'core.filesRefLockTimeout=0', '-c', 'core.packedRefsTimeout=0',
                        'update-ref', '--no-deref', '--stdin')
    state = 'refs/locks/state'

    def read_ref(name):
        return run([GIT, f'--git-dir={store}', 'rev-parse', '-q', '--verify', name], env).stdout.decode().strip()

    r = run(publish, env, data=f'start\ncreate {state} {tree}\nprepare\ncommit\n'.encode())
    p.check('create', r, r.returncode == 0 and read_ref(state) == tree)
    r = run(publish, env, data=f'start\nupdate {state} {next_tree} {tree}\nprepare\ncommit\n'.encode())
    p.check('compare and swap', r, r.returncode == 0 and read_ref(state) == next_tree)
    r = run(publish, env, data=f'start\nupdate {state} {tree} {tree}\nprepare\ncommit\n'.encode())
    p.check('stale swap refused', r, r.returncode != 0 and read_ref(state) == next_tree)
    fixture([GIT, f'--git-dir={store}', 'pack-refs', '--all'], env)
    packed = not (store / state).exists() and state in (store / 'packed-refs').read_text()
    r = run(publish, env, data=f'start\nupdate {state} {tree} {next_tree}\nprepare\ncommit\n'.encode())
    p.check('packed root swap', r, packed and r.returncode == 0 and read_ref(state) == tree)
    legacy = 'refs/locks/legacy/x'
    fixture([GIT, f'--git-dir={store}', 'update-ref', legacy, blob], env)
    fixture([GIT, f'--git-dir={store}', 'update-ref', '-d', state], env)
    r = run(publish, env, data=f'start\ncreate {state} {tree}\ndelete {legacy} {blob}\nprepare\ncommit\n'.encode())
    p.check('migration create and delete', r, r.returncode == 0 and read_ref(state) == tree and read_ref(legacy) == '')

    # for-each-ref: inventory with symbolic targets visible.
    fixture([GIT, f'--git-dir={store}', 'symbolic-ref', 'refs/locks/alias', state], env)
    r = run(store_cmd(store, 'for-each-ref', '--format=%(refname) %(objectname) %(symref)', 'refs/locks/'), env)
    probes['for-each-ref'].check('inventory', r, r.returncode == 0 and r.stdout.decode().splitlines() == [
        f'refs/locks/alias {tree} {state}', f'refs/locks/state {tree} '])

    # symbolic-ref: a direct root is "not symbolic"; a symbolic root is reported
    # without following it, even when its target dangles or is itself symbolic.
    p = probes['symbolic-ref']
    root_check = ('symbolic-ref', '--quiet', '--no-recurse')
    r = run(store_cmd(store, *root_check, state), env)
    p.check('direct root', r, r.returncode == 1 and r.stdout == b'' and r.stderr == b'')
    fixture([GIT, f'--git-dir={store}', 'symbolic-ref', 'refs/locks/dangling', 'refs/private/missing'], env)
    r = run(store_cmd(store, *root_check, 'refs/locks/dangling'), env)
    p.check('dangling symbolic root', r, r.returncode == 0 and r.stdout == b'refs/private/missing\n')
    fixture([GIT, f'--git-dir={store}', 'symbolic-ref', 'refs/locks/chain', 'refs/locks/alias'], env)
    r = run(store_cmd(store, *root_check, 'refs/locks/chain'), env)
    p.check('chained symbolic root, not followed', r, r.returncode == 0 and r.stdout == b'refs/locks/alias\n')

    # Environment: a caller's global configuration must not reach the store.
    (base / 'home' / '.gitconfig').write_text('[locks]\n\tprobe = leaked\n')
    r = run(store_cmd(store, 'config', '--get', 'locks.probe'), env)
    probes[ENVIRONMENT].check('GIT_CONFIG_GLOBAL=/dev/null hides ~/.gitconfig', r, r.returncode == 1 and r.stdout == b'')
    return probes


def locks(env, cwd, *words):
    result = subprocess.run([CLI, *words], env=env, cwd=cwd, capture_output=True, text=True, check=False)
    for line in (result.stdout + result.stderr).splitlines():
        VALIDATOR.validate(json.loads(line))
    return result


def scenario_env(base):
    home = base / 'home'
    home.mkdir()
    env = clean_env(home)
    for name in ('GIT_NO_REPLACE_OBJECTS', 'GIT_NO_LAZY_FETCH', 'GIT_ALLOW_PROTOCOL', 'GIT_TERMINAL_PROMPT'):
        del env[name]
    env.update(GIT_LOCKS_TEST_HOOKS='1', GIT_LOCKS_NOW='100')
    return env


def subject_repo(base, env, object_format='sha1'):
    subject = base / f'subject-{object_format}'
    fixture([GIT, 'init', '-q', f'--object-format={object_format}', str(subject)], env)
    return subject


def store_of(env, cwd):
    result = locks(env, cwd, 'store')
    assert result.returncode == 0, result
    return Path(json.loads(result.stdout)['store'])


class CliMismatch(AssertionError):
    """A git-locks invocation whose exit status or stderr differed from the scenario's expectation."""

    def __init__(self, label, result):
        super().__init__((label, result.args, result.returncode, result.stderr))
        self.result = result


# Below the floor, the store read itself must be what fails: git-locks reports the rejected option.
FLOOR_REFUSAL = "cannot inspect state root: error: unknown option `no-recurse'"


def expect(result, code, label, needle=''):
    if result.returncode != code or needle not in result.stderr:
        raise CliMismatch(label, result)


def files_backend(base):
    env = scenario_env(base)
    subject = subject_repo(base, env)
    expect(locks(env, subject, 'claim', '--job', 'a', '--holder', 'alice', 'x.md'), 0, 'claim')
    store = store_of(env, subject)
    storage = run([GIT, f'--git-dir={store}', 'config', '--get', 'extensions.refstorage'], env).stdout.strip()
    assert storage in (b'', b'files') and (store / 'refs/locks/state').is_file(), (store, storage)
    expect(locks(env, subject, 'claim', '--job', 'b', '--holder', 'bob', 'x.md'), 1, 'conflict', '"event":"refused"')
    expect(locks(env, subject, 'release', '--job', 'a'), 0, 'release')
    expect(locks(env, subject, 'claim', '--job', 'b', '--holder', 'bob', 'x.md'), 0, 'reclaim')
    expect(locks(env, subject, 'doctor'), 0, 'doctor')


def packed_root(base):
    env = scenario_env(base)
    subject = subject_repo(base, env)
    expect(locks(env, subject, 'claim', '--job', 'a', '--holder', 'alice', 'x.md'), 0, 'claim')
    store = store_of(env, subject)
    fixture([GIT, f'--git-dir={store}', 'pack-refs', '--all'], env)
    assert not (store / 'refs/locks/state').exists() and 'refs/locks/state' in (store / 'packed-refs').read_text()
    expect(locks(env, subject, 'check', 'x.md'), 1, 'packed root read')
    expect(locks(env, subject, 'claim', '--job', 'b', '--holder', 'bob', 'y.md'), 0, 'packed root publication')
    expect(locks(env, subject, 'release', '--job', 'a'), 0, 'release')
    expect(locks(env, subject, 'check', 'x.md'), 0, 'released')


def symbolic_root(base):
    env = scenario_env(base)
    subject = subject_repo(base, env)
    store = store_of(env, subject)
    expect(locks(env, subject, 'claim', '--job', 'a', '--holder', 'alice', 'x.md'), 0, 'claim')
    fixture([GIT, f'--git-dir={store}', 'symbolic-ref', 'refs/locks/state', 'refs/private/target'], env)
    before = {str(p.relative_to(store)): p.read_bytes() for p in store.rglob('*') if p.is_file()}
    refusal = 'state authority must use a direct ref, not a symbolic ref'
    expect(locks(env, subject, 'check', 'x.md'), 2, 'symbolic root read', refusal)
    expect(locks(env, subject, 'claim', '--job', 'b', '--holder', 'bob', 'y.md'), 2, 'symbolic root write', refusal)
    assert before == {str(p.relative_to(store)): p.read_bytes() for p in store.rglob('*') if p.is_file()}


def literal_paths(base):
    env = scenario_env(base)
    subject = subject_repo(base, env)
    expect(locks(env, subject, 'claim', '--job', 'a', '--holder', 'alice', 'docs/*.md', 'a[1].md', '?.md'), 0, 'claim')
    for free in ('docs/x.md', 'a1.md', 'x.md'):
        expect(locks(env, subject, 'check', free), 0, f'{free} is not matched by a glob')
    for held in ('docs/*.md', 'a[1].md', '?.md'):
        expect(locks(env, subject, 'check', held), 1, f'{held} is held literally')
    expect(locks(env, subject, 'claim', '--job', 'b', '--holder', 'bob', 'a[1].md'), 1, 'literal conflict', '"event":"refused"')


def sha256_subject(base):
    env = scenario_env(base)
    subject = subject_repo(base, env, 'sha256')
    expect(locks(env, subject, 'claim', '--job', 'a', '--holder', 'alice', 'x.md'), 0, 'claim')
    store = store_of(env, subject)
    subject_format = fixture([GIT, 'config', '--get', 'extensions.objectformat'], env, cwd=subject)
    store_format = run([GIT, f'--git-dir={store}', 'config', '--get', 'extensions.objectformat'], env).stdout.strip()
    root = fixture([GIT, f'--git-dir={store}', 'rev-parse', '--verify', 'refs/locks/state'], env)
    assert subject_format == 'sha256' and store_format in (b'', b'sha1') and len(root) == 40, (subject_format, store_format, root)
    expect(locks(env, subject, 'release', '--job', 'a'), 0, 'release')


def main():
    version = fixture([GIT, 'version'], {'PATH': os.environ['PATH']})
    with tempfile.TemporaryDirectory(prefix='locks-git-compat-') as scratch:
        probes = probe_families(Path(scratch))
    families = {name: probe.accepted for name, probe in probes.items()}
    scenarios = {}
    for name, function in zip(SCENARIOS, (files_backend, packed_root, symbolic_root, literal_paths, sha256_subject)):
        with tempfile.TemporaryDirectory(prefix='locks-git-scenario-') as scratch:
            try:
                function(Path(scratch))
                scenarios[name] = {'ok': True}
            except Exception as error:  # noqa: BLE001 - any failure is this scenario's outcome; keep the others and the receipt
                floor = isinstance(error, CliMismatch) and error.result.returncode == 2 and FLOOR_REFUSAL in error.result.stderr
                scenarios[name] = {'ok': False, 'floor_refusal': floor, 'detail': f'{type(error).__name__}: {error}'[:800]}
    receipt = {'git': version, 'families': {name: {'accepted': probe.accepted, 'checks': probe.checks}
                                            for name, probe in probes.items()},
               'scenarios': scenarios}
    if args.receipt:
        args.receipt.write_text(json.dumps(receipt, indent=2) + '\n')
    for name, probe in probes.items():
        print(f'{"accepts" if probe.accepted else "REJECTS"} {name}', flush=True)
        for check in probe.checks:
            if not check['ok']:
                print(f'    {check["check"]}: exit {check["exit"]}: {check["stderr"].splitlines()[0] if check["stderr"] else ""}')
    for name, outcome in scenarios.items():
        print(f'{"passes" if outcome["ok"] else "FAILS"} scenario {name}', flush=True)
    rejected = {name for name, accepted in families.items() if not accepted}
    assert rejected == expected_rejections, f'{version}: rejected {sorted(rejected)}, expected {sorted(expected_rejections)}'
    if expected_rejections:
        failing = [name for name, outcome in scenarios.items() if not outcome['ok']]
        assert failing == list(SCENARIOS), f'{version}: scenarios {sorted(set(SCENARIOS) - set(failing))} passed below the floor'
        # A fixture or validation error is not evidence of the floor: each scenario must fail on the store read.
        other = {name: outcome['detail'] for name, outcome in scenarios.items() if not outcome['floor_refusal']}
        assert not other, f'{version}: scenarios failed for a reason other than the floor refusal: {other}'
        print(f'{version}: below the floor; rejects {", ".join(sorted(rejected))}', flush=True)
    else:
        assert all(outcome['ok'] for outcome in scenarios.values()), f'{version}: scenario failure {scenarios}'
        print(f'{version}: every family accepted; {len(SCENARIOS)} scenarios passed', flush=True)


main()
