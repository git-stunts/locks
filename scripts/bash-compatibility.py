#!/usr/bin/env python3
"""Fetch pinned Bash inputs, then build and test only in the guarded worker."""
import argparse
import hashlib
import os
import re
import shutil
import signal
import subprocess
import tarfile
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCES = {
    '4.3': ('afc687a28e0e24dc21b988fa159ff9dbcf6b7caa92ade8645cc6d5605cd024d4', 7955839),
    '4.4': ('d86b3392c1202e8ff5a423b302e6284db7f8f435ea9f39b5b1b20fd3ac36dfcb', 9377313),
}
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('operation', choices=['fetch', 'test'])
parser.add_argument('--sources', type=Path, default=ROOT / 'bash-compat-input')
parser.add_argument('--interpreters', type=Path, help='reuse explicitly supplied, locally built interpreters for a test run')
parser.add_argument('--save-interpreters', type=Path,
                    help='after the checks pass, copy the two interpreters built from source into this new directory')
parser.add_argument('--full', action='store_true', help='also run the full production suite through Bash 4.4')
parser.add_argument('--suite-target', default='test-container',
                    help='the make target --full runs: test-container (every suite) or one shard of its TEST_SHARDS')
args = parser.parse_args()
SUITE_TARGET = re.compile(r'test-container|test-shard-[0-9]+')


def bounded(command, timeout, **kwargs):
    process = subprocess.Popen(command, start_new_session=True, **kwargs)
    try:
        code = process.wait(timeout=timeout)
        if code:
            raise subprocess.CalledProcessError(code, command)
    finally:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait()


def require(condition, detail):
    if not condition:
        raise RuntimeError(str(detail))


def verify(path, digest, size):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size == size,
            f'invalid archive type or size: {path}')
    require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, f'archive SHA-256 mismatch: {path}')


def fetch():
    # At most two pinned archives (~17 MiB), plus one bounded partial download.
    args.sources.mkdir(exist_ok=True)
    deadline = time.monotonic() + 120
    for version, (digest, size) in SOURCES.items():
        target = args.sources / f'bash-{version}.tar.gz'
        if target.exists():
            verify(target, digest, size)
            continue
        require(shutil.disk_usage(args.sources).free >= 50 * 1024**3, 'less than 50 GiB free')
        with tempfile.NamedTemporaryFile(dir=args.sources, prefix='download-') as output:
            url = f'https://ftp.gnu.org/gnu/bash/bash-{version}.tar.gz'
            with urllib.request.urlopen(url, timeout=10) as response:
                while True:
                    require(time.monotonic() < deadline, 'download deadline exceeded')
                    block = response.read(65536)
                    if not block:
                        break
                    require(output.tell() + len(block) <= size, 'archive exceeds pinned size')
                    output.write(block)
            output.flush()
            verify(Path(output.name), digest, size)
            # Do not replace a concurrently created or unrelated input.
            os.link(output.name, target)


def extract(archive, destination, version):
    prefix = f'bash-{version}'
    with tarfile.open(archive) as stream:
        members = stream.getmembers()
        require(len(members) < 2000 and sum(m.size for m in members) < 32 * 1024**2,
                'expanded archive exceeds member or byte limit')
        links = []
        for member in members:
            relative = Path(member.name)
            require(not relative.is_absolute() and '..' not in relative.parts, 'unsafe archive path')
            require(relative.parts and relative.parts[0] == prefix, 'unexpected archive root')
            target = destination / relative
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                with stream.extractfile(member) as source, target.open('xb') as output:
                    shutil.copyfileobj(source, output)
                target.chmod(member.mode & 0o777)
            else:
                require(member.issym() and member.name == prefix + '/ChangeLog', 'unexpected archive link or type')
                require(member.linkname == 'CWRU/changelog', 'unexpected archive link target')
                links.append((target, member.linkname))
        for target, link in links:
            target.symlink_to(link)


# The floor check this change replaced. The control run proves the refusal
# test fails against it under real Bash 4.3, for the intended reason.
PRE_FLOOR_CHECK = (
    "if ((BASH_VERSINFO[0] < 4)); then\n"
    "  printf 'git-locks: needs bash 4 or newer (associative arrays); this is %s\\n' \"${BASH_VERSION}\" >&2\n"
    "  exit 2\n"
    "fi\n"
)
FLOOR_CHECK = re.compile(r'^if \(\(BASH_VERSINFO\[0\] < 4 \|\|.*?^  exit 2\nfi\n', re.MULTILINE | re.DOTALL)


def control_run(base, binaries):
    built = (ROOT / 'bin/git-locks').read_text()
    old, replaced = FLOOR_CHECK.subn(lambda _: PRE_FLOOR_CHECK, built)
    require(replaced == 1, f'expected one floor check in bin/git-locks, found {replaced}')
    cli = base / 'git-locks-pre-floor'
    cli.write_text(old)
    cli.chmod(0o700)
    result = subprocess.run(['python3', str(ROOT / 'test/bash-compatibility.py'), '--bash43', binaries[0],
                             '--bash44', binaries[1], '--cli', str(cli)], capture_output=True, check=False)
    print(result.stdout.decode(errors='replace'), end='', flush=True)
    print(result.stderr.decode(errors='replace'), end='', flush=True)
    require(result.returncode != 0, 'refusal test passed against the pre-floor check')
    require(b"UNSUPPORTED BASH NOT REFUSED: ['help'] exited 0" in result.stderr,
            'refusal test failed against the pre-floor check for an unexpected reason')
    print('CONTROL: refusal test fails against the pre-floor check (help exited 0 under Bash 4.3)', flush=True)


def test():
    subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)
    require(SUITE_TARGET.fullmatch(args.suite_target), f'--suite-target must name test-container or a test shard: {args.suite_target!r}')
    require(args.full or args.suite_target == 'test-container', '--suite-target applies only with --full')
    require(not (args.save_interpreters and args.interpreters), '--save-interpreters keeps only interpreters built from source')
    bounded(['python3', str(ROOT / 'test/bash-input-integrity.py')], timeout=None)
    # The runner supplies CPU/memory limits, tmpfs quotas, a process-tree
    # deadline, and continuous data/log guards. Never compile on the host.
    with tempfile.TemporaryDirectory(prefix='locks-bash-compat-') as scratch:
        base = Path(scratch)
        binaries = []
        for version, (digest, size) in SOURCES.items():
            binary = base / f'bash-{version}'
            if args.interpreters:
                shutil.copyfile(args.interpreters / binary.name, binary)
            else:
                archive = args.sources / f'bash-{version}.tar.gz'
                verify(archive, digest, size)
                work = base / 'build'
                work.mkdir()
                try:
                    extract(archive, work, version)
                    source = work / f'bash-{version}'
                    env = dict(os.environ, CFLAGS='-O2')
                    # Compiler output is bounded by the guarded runner's log
                    # cap; no source, objects, or binaries enter an image layer.
                    bounded(['./configure', '--without-bash-malloc', '--disable-nls'],
                            cwd=source, env=env, timeout=240)
                    bounded(['make', '-j2', 'bash'], cwd=source, env=env, timeout=480)
                    shutil.copyfile(source / 'bash', binary)
                    subprocess.run(['strip', str(binary)], check=True, timeout=15)
                finally:
                    shutil.rmtree(work)
            binary.chmod(0o700)
            binaries.append(str(binary))
        # Tests run without a deadline; the CI job's timeout bounds a hang.
        control_run(base, binaries)
        bounded(['python3', str(ROOT / 'test/bash-compatibility.py'),
                 '--bash43', binaries[0], '--bash44', binaries[1]], timeout=None)
        if args.full:
            bounded(['python3', str(ROOT / 'test/bash-floor-suite.py'),
                     '--bash44', binaries[1], '--target', args.suite_target], timeout=None)
        if args.save_interpreters:
            # CI's bash-interpreters job keeps them for every bash-compatibility shard (--interpreters).
            args.save_interpreters.mkdir()
            for binary in binaries:
                shutil.copyfile(binary, args.save_interpreters / Path(binary).name)
            print(f'SAVED: {", ".join(Path(binary).name for binary in binaries)} in {args.save_interpreters}', flush=True)


if args.operation == 'fetch':
    require(args.interpreters is None and args.save_interpreters is None and not args.full
            and args.suite_target == 'test-container',
            'test options do not apply to fetch')
    fetch()
else:
    test()
