#!/usr/bin/env python3
"""The retained-evidence verifier rejects changed, missing, unlisted and escaping paths, and checks receipts (#70)."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import importlib.util
import io
import json
import os
import shutil
import stat
import tempfile
from unittest.mock import patch

VERIFIER = ROOT / 'test/observation/verify-evidence.py'
HISTORICAL_EVIDENCE = 'docs/studies/hierarchical-intentions/evidence'
HISTORICAL_MANIFEST = f'{HISTORICAL_EVIDENCE}/source-manifest.json'
HISTORICAL_SOURCE = f'{HISTORICAL_EVIDENCE}/source'
TARGETS = {
    'docs/studies/membership-observation/evidence': 'docs/studies/membership-observation/evidence/sha256.json',
    'docs/benchmarks/results/2026-09-22': 'docs/benchmarks/results/2026-09-22/sha256.json',
    'docs/benchmarks/results/2026-12-07-single-root': 'docs/benchmarks/results/2026-12-07-single-root/sha256.json',
    HISTORICAL_EVIDENCE: f'{HISTORICAL_EVIDENCE}/sha256.json',
    HISTORICAL_SOURCE: HISTORICAL_MANIFEST,
    'examples/cooperating-workers/recorded-run.json': 'examples/cooperating-workers/recorded-run.sha256.json',
}
OBSERVATIONS = 'docs/benchmarks/results/2026-09-22/observations.csv'
BENCHMARK = 'docs/benchmarks/results/2026-09-22'
checks = 0


def check(condition, detail):
    global checks
    assert condition, detail
    checks += 1


def verify(*args, root=None):
    command = ['python3', str(VERIFIER), *args]
    if root is not None:
        command += ['--root', str(root)]
    # A scratch working directory: the verifier never depends on the caller's cwd.
    with tempfile.TemporaryDirectory(prefix='git-locks-verifier-cwd-') as cwd:
        return subprocess.run(command, cwd=cwd, text=True, capture_output=True, check=False)


def rejected(result, *diagnostics):
    """Require the exact failure lines and exit status."""
    return result.returncode == 1 and result.stderr.splitlines() == list(diagnostics)


def copy_evidence(destination):
    for target, manifest in TARGETS.items():
        if target == HISTORICAL_SOURCE:
            continue  # Both paths are already in the retained evidence directory.
        for relative in {target, manifest}:
            source, copy = ROOT / relative, destination / relative
            if source.is_dir():
                shutil.copytree(source, copy, dirs_exist_ok=True)
            else:
                copy.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source, copy)


def rewrite(path, change):
    data = json.loads(path.read_text())
    change(data)
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + '\n')


def fixture_git(directory, *args):
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull, GIT_AUTHOR_NAME='t', GIT_AUTHOR_EMAIL='t@example.invalid',
               GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@example.invalid')
    subprocess.run(['git', *args], cwd=directory, env=env, check=True, capture_output=True)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


# Independent fixtures isolate the directory walk and manifest classifiers.
with tempfile.TemporaryDirectory(prefix='git-locks-manifest-') as tmp:
    tree = Path(tmp)
    target = tree / 'data'
    target.mkdir()
    (target / 'schema').write_bytes(b'plain fixture\n')
    (tree / 'sha256.json').write_text(json.dumps({'schema': sha256(b'plain fixture\n')}))
    flat_schema = verify('--pair', 'sha256.json', 'data', root=tree)

    # Check the open descriptor's type. The fixture remains an ordinary file on disk.
    spec = importlib.util.spec_from_file_location('retained_evidence_verifier', VERIFIER)
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    actual_fstat = os.fstat
    sample = (target / 'schema').stat()

    def descriptor_type(fd):
        info = actual_fstat(fd)
        if os.path.samestat(info, sample):
            fields = list(info)
            fields[stat.ST_MODE] = stat.S_IFDIR
            return os.stat_result(fields)
        return info

    with patch.object(os, 'open', wraps=os.open) as opening, patch.object(os, 'fstat', descriptor_type):
        _, failures = verifier.verify(tree, 'sha256.json', 'data')
    check(failures == ['not a regular file: data/schema'], failures)
    for filename in ('schema', 'sha256.json'):
        opens = [call for call in opening.call_args_list if call.args[0] == filename]
        check(len(opens) == 1 and opens[0].args[1] & os.O_NOFOLLOW, opens)

    # Distinguish descriptor reads from a second read by pathname.
    actual_fdopen = os.fdopen

    def descriptor_stream(fd, *args, **kwargs):
        if os.path.samestat(actual_fstat(fd), sample):
            return io.BytesIO(b'descriptor stream fixture')
        return actual_fdopen(fd, *args, **kwargs)

    with patch.object(os, 'fdopen', descriptor_stream):
        _, failures = verifier.verify(tree, 'sha256.json', 'data')
    check(failures == ['checksum differs: data/schema'], failures)

    directory_alias = tree / 'alias-dir'
    directory_alias.symlink_to('data', target_is_directory=True)
    alias_file = verify('--pair', 'sha256.json', 'alias-dir/schema', root=tree)
    check(rejected(alias_file, 'not a directory in path: alias-dir/schema'), alias_file)
    alias_manifest = verify('--pair', 'alias-dir/schema', 'data', root=tree)
    check(rejected(alias_manifest, 'not a directory in path: alias-dir/schema'), alias_manifest)

    manifest_alias = tree / 'alias.json'
    manifest_alias.symlink_to('sha256.json')
    alias_result = verify('--pair', 'alias.json', 'data', root=tree)
    check(rejected(alias_result, 'not a regular file: alias.json'), alias_result)

    (target / 'schema').rename(target / 'sample')
    (tree / 'sha256.json').write_text(json.dumps({'sample': sha256(b'plain fixture\n')}))
    (target / 'nested' / 'empty').mkdir(parents=True)
    empty_directory = verify('--pair', 'sha256.json', 'data', root=tree)

    archived = tree / HISTORICAL_SOURCE
    archived.mkdir(parents=True)
    expected = {'prototype.py': b'# historical prototype\n', 'check.py': b'# historical checks\n'}
    for filename, data in expected.items():
        (archived / f'{filename}.txt').write_bytes(data)
    (tree / HISTORICAL_MANIFEST).write_text(json.dumps({
        'baseline_commit': '1' * 40,
        'tested_files': {filename: sha256(data) for filename, data in expected.items()},
    }))
    historical = verify('--pair', HISTORICAL_MANIFEST, HISTORICAL_SOURCE, root=tree)
    dotted = verify('--pair', f'./{HISTORICAL_MANIFEST}', HISTORICAL_SOURCE, root=tree)
    trailing = verify('--pair', HISTORICAL_MANIFEST, f'{HISTORICAL_SOURCE}/', root=tree)
    (archived / 'check.py.txt').write_bytes(b'# later edit\n')
    historical_changed = verify('--pair', f'./{HISTORICAL_MANIFEST}', f'{HISTORICAL_SOURCE}/', root=tree)
    rewrite(tree / HISTORICAL_MANIFEST, lambda document: document['tested_files'].pop('check.py'))
    historical_missing = verify('--pair', HISTORICAL_MANIFEST, f'{HISTORICAL_SOURCE}/', root=tree)

    mismatches = []
    for label, actual, code, stdout, stderr in [
        ('flat schema filename', flat_schema, 0, 'Verified 1 paths in data\n', ''),
        ('empty subdirectory', empty_directory, 1, '', 'empty subdirectory: data/nested/empty\n'),
        ('historical sources', historical, 0, f'Verified 2 paths in {HISTORICAL_SOURCE}\n', ''),
        ('dotted manifest', dotted, 0, f'Verified 2 paths in {HISTORICAL_SOURCE}\n', ''),
        ('trailing target slash', trailing, 0, f'Verified 2 paths in {HISTORICAL_SOURCE}/\n', ''),
        ('changed historical source', historical_changed, 1, '', f'checksum differs: {HISTORICAL_SOURCE}/check.py.txt\n'),
        ('missing historical digest', historical_missing, 1, '',
         f'{HISTORICAL_MANIFEST}: tested_files must contain check.py and prototype.py\n'),
    ]:
        if (actual.returncode, actual.stdout, actual.stderr) != (code, stdout, stderr):
            mismatches.append((label, actual))
    check(not mismatches, mismatches)


# Golden: every retained directory verifies, one "Verified <n> paths" line each.
result = verify()
check(result.returncode == 0, result)
lines = result.stdout.splitlines()
for target, manifest in TARGETS.items():
    document = json.loads((ROOT / manifest).read_text())
    listed = len(document['tested_files'] if manifest == HISTORICAL_MANIFEST else document)
    check(f'Verified {listed} paths in {target}' in lines, (target, lines))
check(len([line for line in lines if line.startswith('Verified ')]) == len(TARGETS), lines)

with tempfile.TemporaryDirectory(prefix='git-locks-evidence-') as tmp:
    scratch = Path(tmp)

    def fresh():
        tree = scratch / 'fixture'
        if tree.exists():
            shutil.rmtree(tree)
        copy_evidence(tree)
        return tree

    # A copied tree that is not a Git repository verifies: nothing is read from HEAD.
    plain = fresh()
    result = verify(root=plain)
    check(result.returncode == 0 and result.stdout.count('Verified ') == len(TARGETS), result)

    # The default run checks the historical source binding even when the outer hash was refreshed.
    tree = fresh()
    source_file = 'source/check.py.txt'
    changed = tree / HISTORICAL_EVIDENCE / source_file
    changed.write_bytes(changed.read_bytes() + b'# later edit\n')
    rewrite(tree / TARGETS[HISTORICAL_EVIDENCE], lambda m: m.__setitem__(source_file, sha256(changed.read_bytes())))
    result = verify(root=tree)
    check(rejected(result, f'checksum differs: {HISTORICAL_EVIDENCE}/{source_file}'), result)
    check(f'in {HISTORICAL_EVIDENCE}\n' in result.stdout, result)

    # One changed byte of observations.csv names that file.
    tree = fresh()
    path = tree / OBSERVATIONS
    data = bytearray(path.read_bytes())
    data[0] ^= 1
    path.write_bytes(bytes(data))
    result = verify(root=tree)
    check(rejected(result, f'checksum differs: {OBSERVATIONS}'), result)
    check(f'in {BENCHMARK}' not in result.stdout, result.stdout)
    print('negative: mutated byte ->', result.stderr.strip())

    # A deleted manifest-listed file names the path.
    tree = fresh()
    (tree / BENCHMARK / 'summary.csv').unlink()
    result = verify(root=tree)
    check(rejected(result, f'missing: {BENCHMARK}/summary.csv'), result)
    print('negative: missing file ->', result.stderr.strip())

    # An unlisted file, at the top or nested, names the path.
    tree = fresh()
    (tree / BENCHMARK / 'extra.txt').write_text('unlisted\n')
    nested = tree / 'docs/studies/membership-observation/evidence/family-38-00/extra.json'
    nested.write_text('{}\n')
    result = verify(root=tree)
    membership = 'docs/studies/membership-observation/evidence'
    check(rejected(result,
                   f'not listed in {TARGETS[membership]}: {membership}/family-38-00/extra.json',
                   f'not listed in {TARGETS[BENCHMARK]}: {BENCHMARK}/extra.txt'), result)
    print('negative: unlisted file ->', result.stderr.strip())

    # A symbolic link is not regular evidence, even when it points at listed bytes.
    tree = fresh()
    link = tree / BENCHMARK / 'summary.csv'
    link.unlink()
    link.symlink_to(tree / BENCHMARK / 'fixtures.csv')
    result = verify(root=tree)
    check(rejected(result, f'not a regular file: {BENCHMARK}/summary.csv'), result)

    # A subdirectory the walk cannot read fails verification instead of hiding what it holds.
    tree = fresh()
    hidden = tree / BENCHMARK / 'hidden'
    hidden.mkdir()
    (hidden / 'unlisted.txt').write_text('unlisted\n')
    hidden.chmod(0)
    try:
        result = verify(root=tree)
    finally:
        hidden.chmod(0o700)
    check(rejected(result, f'cannot list: {BENCHMARK}/hidden'), result)

    # A listed file the verifier cannot read fails its target; the other targets are still checked.
    tree = fresh()
    locked = tree / OBSERVATIONS
    locked.chmod(0)
    try:
        result = verify(root=tree)
    finally:
        locked.chmod(0o600)
    check(rejected(result, f'unreadable: {OBSERVATIONS}: Permission denied'), result)
    check('Verified 1 paths in examples/cooperating-workers/recorded-run.json' in result.stdout.splitlines(), result)

    # A missing manifest names the manifest instead of raising.
    tree = fresh()
    (tree / TARGETS[BENCHMARK]).unlink()
    result = verify(root=tree)
    check(rejected(result, f'missing manifest: {TARGETS[BENCHMARK]}'), result)

    # A manifest entry that leaves its directory is rejected and named.
    for escape in ('../escape.txt', '/etc/passwd', 'a/../../escape.txt', './summary.csv', 'a//b', ''):
        tree = fresh()
        rewrite(tree / TARGETS[BENCHMARK], lambda m, e=escape: m.__setitem__(e, '0' * 64))
        result = verify(root=tree)
        check(rejected(result, f'{TARGETS[BENCHMARK]}: path {escape!r} is outside its directory or not normalized'), (escape, result))

    # A single-file target lists exactly that file.
    tree = fresh()
    rewrite(tree / TARGETS['examples/cooperating-workers/recorded-run.json'], lambda m: m.__setitem__('demo.sh', '0' * 64))
    result = verify(root=tree)
    check(rejected(result, 'listed outside a single-file target: examples/cooperating-workers/demo.sh'), result)

    # SHA-1 and SHA-256 hex are both accepted, chosen by length; a wrong SHA-1 still fails; other lengths are refused.
    tree = fresh()
    observations = (tree / OBSERVATIONS).read_bytes()
    rewrite(tree / TARGETS[BENCHMARK], lambda m: m.__setitem__('observations.csv', hashlib.sha1(observations).hexdigest()))
    result = verify(root=tree)
    check(result.returncode == 0, result)
    rewrite(tree / TARGETS[BENCHMARK], lambda m: m.__setitem__('observations.csv', '0' * 40))
    result = verify(root=tree)
    check(rejected(result, f'checksum differs: {OBSERVATIONS}'), result)
    rewrite(tree / TARGETS[BENCHMARK], lambda m: m.__setitem__('observations.csv', 'A' * 64))
    result = verify(root=tree)
    check(rejected(result, f'{TARGETS[BENCHMARK]}: {OBSERVATIONS} has no SHA-1 or SHA-256 lowercase hex digest'), result)

    # The index, not HEAD: an evidence change that is staged but not committed verifies.
    tree = fresh()
    fixture_git(tree, 'init', '-q')
    fixture_git(tree, 'add', '--all')
    fixture_git(tree, 'commit', '-qm', 'evidence')
    path = tree / BENCHMARK / 'summary.csv'
    path.write_bytes(path.read_bytes() + b'# staged addition\n')
    rewrite(tree / TARGETS[BENCHMARK], lambda m: m.__setitem__('summary.csv', sha256(path.read_bytes())))
    fixture_git(tree, 'add', '--all')
    result = verify(root=tree)
    check(result.returncode == 0 and f'in {BENCHMARK}' in result.stdout, result)

    # Receipts in the shared schema bind source, scripts, tools, seed, command, environment and artifacts.
    def receipt_tree(name):
        tree = scratch / name
        files = {'source/bin/git-locks': b'#!/usr/bin/env bash\n', 'scripts/run.sh': b'echo run\n',
                 'artifacts/result.json': b'{"ok": true}\n'}
        for relative, data in files.items():
            (tree / 'evidence' / relative).parent.mkdir(parents=True, exist_ok=True)
            (tree / 'evidence' / relative).write_bytes(data)
        receipt = {
            'schema': 'git-locks-evidence-receipt/1',
            'implementation': 'bash-reference',
            'source': {'revision': 'a' * 40, 'files': {'source/bin/git-locks': sha256(files['source/bin/git-locks'])}},
            'scripts': {'scripts/run.sh': sha256(files['scripts/run.sh'])},
            'tools': {'git': {'version': '2.39.0'}},
            'fixture_seed': 7,
            'command': ['bash', 'scripts/run.sh'],
            'environment': {'LC_ALL': 'C'},
            'artifacts': {'artifacts/result.json': sha256(files['artifacts/result.json'])},
        }
        (tree / 'evidence/receipt.json').write_text(json.dumps(receipt, indent=2) + '\n')
        return tree

    pair = ('--pair', 'evidence/receipt.json', 'evidence')
    tree = receipt_tree('receipt-ok')
    result = verify(*pair, '--json', root=tree)
    check(result.returncode == 0, result)
    report = json.loads(result.stdout)
    # Integrity is reported apart from coverage and review, which a hash check cannot establish.
    check(report == [{'target': 'evidence', 'manifest': 'evidence/receipt.json', 'integrity': 'pass', 'paths': 3,
                      'coverage': 'not evaluated', 'review': 'not evaluated', 'failures': []}], report)

    tree = receipt_tree('receipt-source')
    (tree / 'evidence/source/bin/git-locks').write_bytes(b'#!/usr/bin/env bash\nchanged\n')
    result = verify(*pair, '--json', root=tree)
    check(rejected(result, 'checksum differs: evidence/source/bin/git-locks'), result)
    report = json.loads(result.stdout)
    check(report[0]['integrity'] == 'fail' and report[0]['coverage'] == 'not evaluated', report)
    print('negative: receipt source mismatch ->', result.stderr.strip())

    tree = receipt_tree('receipt-seed')
    rewrite(tree / 'evidence/receipt.json', lambda r: r.pop('fixture_seed'))
    result = verify(*pair, root=tree)
    check(rejected(result, "evidence/receipt.json: receipt invalid at (receipt): 'fixture_seed' is a required property"), result)
    print('negative: receipt without fixture seed ->', result.stderr.strip())

    # Every source binding is checked: an archive is a retained path whose bytes are hashed, never a bare digest.
    tree = receipt_tree('receipt-archive')
    (tree / 'evidence/source/bin/git-locks').unlink()
    (tree / 'evidence/source/bin').rmdir()
    (tree / 'evidence/source/source.tar').write_bytes(b'archive bytes\n')
    rewrite(tree / 'evidence/receipt.json', lambda r: r.__setitem__(
        'source', {'revision': 'a' * 40, 'archive': {'source/source.tar': sha256(b'archive bytes\n')}}))
    result = verify(*pair, root=tree)
    check(result.returncode == 0, result)
    (tree / 'evidence/source/source.tar').write_bytes(b'other archive\n')
    result = verify(*pair, root=tree)
    check(rejected(result, 'checksum differs: evidence/source/source.tar'), result)
    (tree / 'evidence/source/source.tar').unlink()
    result = verify(*pair, root=tree)
    check(rejected(result, 'missing: evidence/source/source.tar', 'empty subdirectory: evidence/source'), result)
    print('negative: receipt archive not retained ->', result.stderr.strip())
    schema_prefix = 'evidence/receipt.json: receipt invalid at'
    revision_only = {'revision': 'a' * 40}
    for name, change, message in [
        ('bare-digest', lambda r: r['source'].update({'archive_sha256': 'b' * 64}),
         f"{schema_prefix} source: Additional properties are not allowed ('archive_sha256' was unexpected)"),
        ('no-binding', lambda r: r.__setitem__('source', revision_only),
         f'{schema_prefix} source: {revision_only!r} is not valid under any of the given schemas'),
        ('tool-digest', lambda r: r['tools']['git'].update({'sha256': 'c' * 64}),
         f"{schema_prefix} tools/git: Additional properties are not allowed ('sha256' was unexpected)"),
    ]:
        tree = receipt_tree('receipt-' + name)
        rewrite(tree / 'evidence/receipt.json', change)
        result = verify(*pair, root=tree)
        check(rejected(result, message), (name, result))

    # A missing directory target is named as missing.
    tree = scratch / 'no-target'
    tree.mkdir()
    shutil.copyfile(ROOT / TARGETS[BENCHMARK], tree / 'manifest.json')
    result = verify('--pair', 'manifest.json', 'gone', root=tree)
    check(rejected(result, 'missing target: gone'), result)

    tree = receipt_tree('receipt-unlisted')
    (tree / 'evidence/artifacts/extra.json').write_text('{}\n')
    result = verify(*pair, root=tree)
    check(rejected(result, 'not listed in evidence/receipt.json: evidence/artifacts/extra.json'), result)

# The cooperating-workers run carries no unchecked source pin.
recorded = json.loads((ROOT / 'examples/cooperating-workers/recorded-run.json').read_text())
check('source_sha256' not in recorded, sorted(recorded))
print('negative: stale source pin -> source_sha256 removed from recorded-run.json')

print(f'evidence verifier: {checks} checks passed')
