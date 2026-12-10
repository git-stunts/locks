"""Verify the signed Linux parity input with the README's consumer verifier."""

import argparse
import hashlib
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LINUX_TARGET = 'x86_64-unknown-linux-gnu'
WORKFLOW = 'https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main'
ISSUER = 'https://token.actions.githubusercontent.com'
INVENTORY = ('release-manifest.json', 'SHA256SUMS', 'SHA256SUMS.sigstore.json')
ASSETS = (*INVENTORY, 'git-locks', 'git-locks.schema.json', f'git-locks-preview-{LINUX_TARGET}',
          'git-locks-preview-aarch64-apple-darwin')
HOST_LOG = 'verification.txt'
SOURCE_LIMIT = 64 * 1024 * 1024
LOG_LIMIT = 1024 * 1024
RECORD_LIMIT = 64 * 1024


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def verification_block(source=ROOT):
    block = re.search(r'<!-- begin release verification -->\n\x60\x60\x60sh\n(.*?)\x60\x60\x60\n<!-- end release verification -->',
                      (source / 'README.md').read_text(), re.DOTALL)
    if block is None:
        raise ValueError('README release verification block is missing')
    return block[1]


def verify_signed_linux(bundle, revision, cosign, trusted_root, log, source=ROOT):
    bundle, cosign, trusted_root = (path.resolve() for path in (bundle, cosign, trusted_root))
    if any(path.is_relative_to(bundle) for path in (cosign, trusted_root)):
        raise ValueError('Cosign and the trusted Sigstore root must come from outside the release bundle')
    if not bundle.is_dir() or not cosign.is_file() or not os.access(cosign, os.X_OK) or not trusted_root.is_file():
        raise ValueError('the bundle, executable Cosign and trusted Sigstore root are required')
    # Use the independent trust root with the documented Cosign invocation.
    offline = '''cosign() {
        verb=$1
        shift
        "$PARITY_COSIGN" "$verb" --trusted-root "$PARITY_SIGSTORE_ROOT" "$@"
    }
    '''
    environment = dict(os.environ, PARITY_COSIGN=str(cosign), PARITY_SIGSTORE_ROOT=str(trusted_root))
    command = ['sh', '-c', offline + verification_block(source), 'verify-git-locks.sh', WORKFLOW]
    with log.open('wb') as stream, subprocess.Popen(command, cwd=bundle, env=environment, stdout=subprocess.PIPE,
                                                   stderr=subprocess.STDOUT, start_new_session=True) as process:
        with process.stdout as output:
            while block := output.read(65536):
                if stream.tell() + len(block) > LOG_LIMIT:
                    try:
                        os.killpg(process.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    raise ValueError('release verification log exceeds its reserved allowance')
                stream.write(block)
        code = process.wait()
    if code:
        raise ValueError(f'release verification failed (exit {code})')
    candidate, identity = identify_linux(bundle, revision, source)
    identity['signature'] = {
        'method': 'host README verifier', 'workflow': WORKFLOW, 'issuer': ISSUER, 'cosign_sha256': digest(cosign),
        'trusted_root_sha256': digest(trusted_root), 'verification_log_sha256': digest(log),
        'inventory_sha256': {name: digest(bundle / name) for name in INVENTORY},
    }
    return candidate, identity


def identify_linux(bundle, revision, source=ROOT):
    manifest = json.loads((bundle / 'release-manifest.json').read_text())
    if manifest['source_commit'] != revision:
        raise ValueError('signed release source commit mismatch')
    candidates = manifest.get('rust_candidates', [])
    declared = {candidate['filename'] for candidate in candidates}
    if any((bundle / name).exists() and name not in declared for name in ASSETS if name.startswith('git-locks-preview-')):
        raise ValueError('a staged candidate is absent from the signed manifest')
    entry = next((entry for entry in candidates if entry['target'] == LINUX_TARGET), None)
    if entry is None:
        raise ValueError(f'signed Linux target is missing: {LINUX_TARGET}')
    stamped = f'# git-locks-release-source: {revision}\n'.encode()
    if ((bundle / 'git-locks').read_bytes() != (source / 'bin/git-locks').read_bytes() + stamped
            or (bundle / 'git-locks.schema.json').read_bytes() != (source / 'schema/git-locks.schema.json').read_bytes()
            or entry['cargo_lock_sha256'] != digest(source / 'Cargo.lock')):
        raise ValueError('signed release inputs do not match the parity checkout')
    candidate = bundle / entry['filename']
    if not candidate.is_file():
        raise ValueError('the signed Linux candidate must be a regular file')
    with candidate.open('rb') as stream:
        header = stream.read(20)
    if not header.startswith(b'\x7fELF\x02\x01') or header[18:20] != b'\x3e\x00':
        raise ValueError(f'the signed Linux candidate is not a native {LINUX_TARGET} executable')
    sha = digest(candidate)
    if (bundle / 'SHA256SUMS').read_bytes().splitlines().count(f'{sha}  {candidate.name}'.encode()) != 1:
        raise ValueError('signed Linux candidate checksum mismatch')

    return candidate, {'source_commit': revision, 'target': LINUX_TARGET, 'filename': candidate.name,
                       'sha256': sha, 'rustc': entry['rustc_version']}


def verify_guarded_linux(bundle, revision, expected, evidence):
    record = bundle / 'verification.json'
    if digest(record) != expected:
        raise ValueError('host verification record differs from the guarded invocation')
    verified = json.loads(record.read_text())
    signature = verified['signature']
    if (signature['workflow'], signature['issuer']) != (WORKFLOW, ISSUER):
        raise ValueError('host verification used the wrong workflow or issuer')
    copied = (HOST_LOG, 'trusted_root.json', *INVENTORY)
    hashes = {HOST_LOG: signature['verification_log_sha256'], 'trusted_root.json': signature['trusted_root_sha256'],
              **signature['inventory_sha256']}
    if set(hashes) != set(copied) or any(digest(bundle / name) != hashes[name] for name in copied):
        raise ValueError('signed inventory or verifier evidence changed after host verification')
    _, separator, python = verification_block().partition("python3 - <<'PYVERIFY'\n")
    if not separator or not python.endswith('PYVERIFY\n'):
        raise ValueError('README inventory verifier is missing')
    with (evidence / 'inventory.log').open('w') as log:
        result = subprocess.run([sys.executable, '-c', python.removesuffix('PYVERIFY\n')], cwd=bundle,
                                stdout=log, stderr=subprocess.STDOUT, check=False)
    if result.returncode:
        raise ValueError('guarded release checksum verification failed; see signed/inventory.log')
    candidate, identity = identify_linux(bundle, revision)
    if not os.access(candidate, os.X_OK):
        raise ValueError('the staged Linux candidate must be executable')
    if identity != {key: value for key, value in verified.items() if key != 'signature'}:
        raise ValueError('guarded candidate identity differs from the host verification')
    for name in ('verification.json', *copied):
        shutil.copyfile(bundle / name, evidence / name)
    return candidate, verified


def stage_inputs(files, remaining):
    """Bound both the advertised sizes and the bytes actually read before verification."""
    message = 'signed source inputs exceed the 64 MiB worker limit'
    if sum(source.stat().st_size for source, _ in files) > remaining:
        raise ValueError(message)
    for source, destination in files:
        with source.open('rb') as incoming, destination.open('xb') as outgoing:
            while data := incoming.read(min(remaining + 1, 1024 * 1024)):
                if len(data) > remaining:
                    raise ValueError(message)
                outgoing.write(data)
                remaining -= len(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bundle', type=Path, required=True)
    parser.add_argument('--cosign', type=Path, required=True)
    parser.add_argument('--sigstore-root', type=Path, required=True)
    parser.add_argument('--output', type=Path, help='new evidence directory inside /work/artifacts')
    parser.add_argument('--implementation', choices=('rust', 'both'), default='both')
    args = parser.parse_args()
    bundle, cosign, trust = (path.resolve() for path in (args.bundle, args.cosign, args.sigstore_root))
    if any(path.is_relative_to(bundle) for path in (cosign, trust)):
        parser.error('Cosign and the trusted Sigstore root must come from outside the release bundle')
    git_environment = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    # Match the source inventory environment used by docker-run.py.
    git_environment.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull, GIT_NO_REPLACE_OBJECTS='1')
    status = subprocess.run(['git', 'status', '--porcelain=v1', '--untracked-files=all'], cwd=ROOT,
                            env=git_environment, stdout=subprocess.PIPE, check=False)
    if status.returncode or status.stdout:
        parser.error('signed parity requires a clean checkout of the bundle source')
    revision = subprocess.check_output(['git', 'rev-parse', '--verify', 'HEAD^{commit}'], cwd=ROOT,
                                       env=git_environment, text=True).strip()
    try:
        receipts = ROOT / '.test-results'
        if receipts.is_symlink():
            raise ValueError('signed parity requires a local evidence directory')
        receipts.mkdir(exist_ok=True)
        with (tempfile.TemporaryDirectory(prefix='parity-signed.', dir=receipts) as scratch,
              tempfile.TemporaryDirectory(prefix='parity-host.', dir=receipts) as host):
            stage, controls = Path(scratch), Path(host)
            export_root = Path('/work/artifacts')
            output = args.output if args.output is not None else export_root / stage.name
            if export_root not in output.parents or '..' in output.parts:
                parser.error('--output must name a new directory inside /work/artifacts')
            relative = output.relative_to(export_root)
            if 'receipt.json' in relative.parts:
                parser.error('--output cannot use the reserved receipt.json name')
            retained = ROOT / '.test-results/artifacts' / relative
            if os.path.lexists(retained):
                parser.error(f'evidence destination already exists: {retained}')
            print(f'Signed parity evidence destination: {retained}', flush=True)
            listing = subprocess.check_output(['git', 'ls-tree', '-rlz', revision], cwd=ROOT, env=git_environment)
            committed_bytes = sum(int(row.split(b'\t', 1)[0].split()[-1]) for row in listing.split(b'\0') if row)
            frozen_root = controls / 'trusted_root.json'
            inputs = [(bundle / name, stage / name) for name in ASSETS if (bundle / name).is_file()]
            inputs.append((trust, frozen_root))
            stage_inputs(inputs, SOURCE_LIMIT - committed_bytes - LOG_LIMIT - RECORD_LIMIT)
            for name in ('README.md', 'bin/git-locks', 'schema/git-locks.schema.json', 'Cargo.lock',
                         'scripts/docker-run.py', 'scripts/evidence_integrity.py', 'schema/evidence-receipt.schema.json'):
                path = controls / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(subprocess.check_output(['git', 'cat-file', 'blob', f'{revision}:{name}'],
                                                         cwd=ROOT, env=git_environment))
            runner = controls / 'scripts/docker-run.py'
            verifier = controls / 'cosign'
            shutil.copy(cosign, verifier)
            shutil.copyfile(frozen_root, stage / 'trusted_root.json')
            log = stage / HOST_LOG
            try:
                candidate, identity = verify_signed_linux(stage, revision, verifier, frozen_root, log, controls)
            finally:
                if log.is_file():
                    print(log.read_text(errors='replace'), end='', flush=True)
            candidate.chmod(candidate.stat().st_mode | stat.S_IXUSR)
            record = stage / 'verification.json'
            encoded = (json.dumps(identity, indent=2) + '\n').encode()
            if len(encoded) > RECORD_LIMIT:
                raise ValueError('verification record exceeds its reserved allowance')
            record.write_bytes(encoded)
            return subprocess.run([
                sys.executable, str(runner), '--signed-source', revision, stage.name,
                'python3', 'scripts/linux-parity.py', '--revision', revision,
                '--git-profile', 'worker', '--output', str(output), '--implementation', args.implementation,
                '--signed-bundle', stage.name, '--signed-verification-sha256', digest(record),
            ], cwd=ROOT, check=False).returncode
    except (OSError, ValueError) as error:
        parser.exit(1, f'signed parity: {error}\n')


if __name__ == '__main__':
    sys.exit(main())
