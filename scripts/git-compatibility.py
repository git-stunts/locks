#!/usr/bin/env python3
"""Fetch pinned Git sources, then build and test one release only in the guarded worker."""
import argparse
import hashlib
import os
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# The minimum Git CLI. README.md and docs/git-compatibility.md must name it;
# test/git-floor-docs.py keeps the three in agreement.
FLOOR = '2.39.0'
# Release: (SHA-256 and byte size of git-<release>.tar.xz from
# https://www.kernel.org/pub/software/scm/git/sha256sums.asc, the families the
# binary must reject, and whether it runs the full contract suite). Only the floor
# runs it: below the floor a store-reading line hangs (git-stunts/locks#221).
SOURCES = {
    '2.31.0': ('e8f162cbdb3283e13cd7388d864ed23485f1b046a19e969f12ed2685fb789a40', 6414252,
               ('environment', 'symbolic-ref'), False),
    '2.38.5': ('f1b3d39684545a1954a3ab6e11972405c8eb2cf16ae069e96d0502d97843aea5', 7098548,
               ('symbolic-ref',), False),
    FLOOR: ('ba199b13fb5a99ca3dec917b0bd736bc0eb5a9df87737d435eddfdf10d69265b', 7157548, (), True),
}
# Only the `git` binary is built: every command git-locks and its tests run is
# a builtin. The worker's guard counts every generated non-object byte against
# one budget, so the full `all` target (one hardlink per dashed builtin, plus
# helper programs and translations) does not fit; neither do the sources the
# build never reads.
MAKE_FLAGS = ['NO_PERL=1', 'NO_PYTHON=1', 'NO_TCLTK=1', 'NO_GETTEXT=1', 'NO_CURL=1', 'NO_EXPAT=1',
              'NO_OPENSSL=1', 'SKIP_DASHED_BUILT_INS=1', 'CFLAGS=-O2']
# What a release without `symbolic-ref --no-recurse` prints through the CLI.
MISSING_OPTION = b"unknown option `no-recurse'"
# Translations and the Tcl/Tk tools. Everything else stays: the Makefile
# includes gitweb/Makefile from 2.38 on, and command-list.h and config-list.h
# are generated from Documentation/.
UNUSED_SOURCES = {'git-gui', 'gitk-git', 'po'}

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('operation', choices=['fetch', 'test', 'parity'])
parser.add_argument('--release', required=True, choices=sorted(SOURCES))
parser.add_argument('--sources', type=Path, default=ROOT / 'git-compat-input')
parser.add_argument('--suite-target', default='test-container',
                    help='the make target the contract suite runs: test-container (every suite) or one shard of its TEST_SHARDS')
parser.add_argument('--revision', help='source commit for the parity receipt')
parser.add_argument('--output', help='directory for parity evidence inside the guarded worker')
parser.add_argument('--implementation', choices=('bash', 'rust', 'both'), default='both')
parser.add_argument('--schedules', action='store_true', help='retain deterministic schedules in the parity receipt')
args = parser.parse_args()
if args.output is not None and args.operation != 'parity':
    parser.error('--output applies only to parity')
DIGEST, SIZE, REJECTS, FULL_SUITE = SOURCES[args.release]
ARCHIVE = args.sources / f'git-{args.release}.tar.xz'
# A shard's receipt carries the shard name, so shard jobs never write the same receipt.
SUITE_RECEIPT = f'git-{args.release}-suite.txt' if args.suite_target == 'test-container' else \
    f'git-{args.release}-{args.suite_target}-suite.txt'


def require(condition, detail):
    if not condition:
        raise RuntimeError(str(detail))


def verify(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size == SIZE,
            f'invalid archive type or size: {path}')
    require(hashlib.sha256(path.read_bytes()).hexdigest() == DIGEST, f'archive SHA-256 mismatch: {path}')


def fetch():
    args.sources.mkdir(exist_ok=True)
    if ARCHIVE.exists():
        verify(ARCHIVE)
        return
    require(shutil.disk_usage(args.sources).free >= 50 * 1024**3, 'less than 50 GiB free')
    with tempfile.NamedTemporaryFile(dir=args.sources, prefix='download-') as output:
        url = f'https://www.kernel.org/pub/software/scm/git/{ARCHIVE.name}'
        with urllib.request.urlopen(url, timeout=10) as response:
            while block := response.read(65536):
                require(output.tell() + len(block) <= SIZE, 'archive exceeds pinned size')
                output.write(block)
        output.flush()
        verify(Path(output.name))
        # Do not replace a concurrently created or unrelated input.
        os.link(output.name, ARCHIVE)


def extract(destination):
    prefix = f'git-{args.release}'
    with tarfile.open(ARCHIVE) as stream:
        members = stream.getmembers()
        require(len(members) < 6000 and sum(m.size for m in members) < 64 * 1024**2,
                'expanded archive exceeds member or byte limit')
        for member in members:
            relative = Path(member.name)
            require(not relative.is_absolute() and '..' not in relative.parts, 'unsafe archive path')
            require(relative.parts and relative.parts[0] == prefix, 'unexpected archive root')
            if len(relative.parts) > 1 and relative.parts[1] in UNUSED_SOURCES:
                continue
            target = destination / relative
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                with stream.extractfile(member) as source, target.open('xb') as output:
                    shutil.copyfileobj(source, output)
                target.chmod(member.mode & 0o755)
            else:
                # The one link upstream ships is a convenience copy of the
                # release notes; the build does not need it, so it is skipped.
                require(member.issym() and member.name == prefix + '/RelNotes'
                        and member.linkname == f'Documentation/RelNotes/{args.release}.txt',
                        'unexpected archive link or type')


def build(base):
    """Build and install the pinned release under base/install; return its bin directory."""
    verify(ARCHIVE)
    work = base / 'build'
    work.mkdir()
    install = base / 'install'
    try:
        extract(work)
        source = work / f'git-{args.release}'
        # No deadline here: the guarded runner bounds process time, CPU,
        # memory, temporary storage and log volume; the CI job bounds a hang.
        flags = [*MAKE_FLAGS, f'prefix={install}']
        subprocess.run(['make', '-j2', *flags, 'git'], cwd=source, check=True, stdout=subprocess.DEVNULL)
        # Install by hand what `make install` would for these commands: the
        # binary, the default templates its prefix names (git init warns
        # without them), and the exec-path entry subcommands re-execute.
        # No transport helpers (git-upload-pack, git-receive-pack, remote
        # helpers) are installed: no test clones, fetches or pushes today. A
        # test that does would reach the worker's system Git through PATH.
        (install / 'bin').mkdir(parents=True)
        shutil.copy2(source / 'git', install / 'bin/git')
        subprocess.run(['make', '-C', 'templates', *flags, 'install'], cwd=source, check=True, stdout=subprocess.DEVNULL)
        (install / 'libexec/git-core').mkdir(parents=True)
        (install / 'libexec/git-core/git').symlink_to('../../bin/git')
    finally:
        shutil.rmtree(work)
    version = subprocess.check_output([str(install / 'bin/git'), 'version'], text=True).strip()
    require(version == f'git version {args.release}', f'built binary reports {version!r}')
    print(f'BUILT: {version} from {ARCHIVE.name} sha256 {DIGEST}', flush=True)
    return install / 'bin'


def suite(selected, receipts):
    """Run every recipe line of make <--suite-target> with the built Git first on PATH."""
    trace = selected.parent / 'invocations'
    shim = selected.parent / 'selector'
    shim.mkdir()
    # Count invocations so a run that never reached the built binary cannot pass.
    (shim / 'git').write_text('#!/bin/sh\n'
                              f'printf 1 >> {shlex.quote(str(trace))} || exit 2\n'
                              f'exec {shlex.quote(str(selected / "git"))} "$@"\n')
    (shim / 'git').chmod(0o700)
    env = dict(os.environ, PATH=str(shim) + os.pathsep + os.environ['PATH'])
    lines = subprocess.check_output(['make', '-s', '-n', args.suite_target], cwd=ROOT, text=True).splitlines()
    # Every target starts with the Docker guard; the whole suite has more than 20 lines, a shard at least one suite.
    require(len(lines) > (20 if args.suite_target == 'test-container' else 1),
            f'unexpected {args.suite_target} recipe: {lines}')
    outcomes = []
    missing_option = []
    for line in lines:
        result = subprocess.run(['sh', '-c', line], cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                check=False)
        sys.stdout.buffer.write(result.stdout)
        code = result.returncode
        outcomes.append((line, code))
        if code and MISSING_OPTION in result.stdout:
            missing_option.append(line)
        print(f'SUITE {"pass" if code == 0 else f"FAIL exit {code}"}: {line}', flush=True)
    count = trace.stat().st_size if trace.exists() else 0
    print(f'SUITE git {args.release}: {sum(c == 0 for _, c in outcomes)}/{len(outcomes)} recipe lines passed; '
          f'{count} invocations of the built git', flush=True)
    (receipts / SUITE_RECEIPT).write_text(
        ''.join(f'{code}\t{line}\n' for line, code in outcomes) + f'invocations\t{count}\n')
    require(count > 0, 'the suite never invoked the built git')
    return [line for line, code in outcomes if code], missing_option


def test():
    subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)
    require(re.fullmatch(r'test-container|test-shard-[0-9]+', args.suite_target),
            f'--suite-target must name test-container or a test shard: {args.suite_target!r}')
    require(FULL_SUITE or args.suite_target == 'test-container',
            f'--suite-target applies only to a release that runs the contract suite, not {args.release}')
    receipts = Path('/work/artifacts')
    with tempfile.TemporaryDirectory(prefix='locks-git-compat-') as scratch:
        selected = build(Path(scratch))
        subprocess.run([sys.executable, str(ROOT / 'test/git-compatibility.py'), '--git', str(selected),
                        '--reject', ','.join(REJECTS), '--receipt', str(receipts / f'git-{args.release}.json')],
                       check=True)
        if not FULL_SUITE:
            return
        failed, missing_option = suite(selected, receipts)
        if REJECTS:
            # Below the floor the contract suite must fail, and for the reason
            # the inventory found; a pass would mean the floor is not tight. No
            # release takes this branch until #221 lets 2.38.5 run the suite again.
            require(failed, f'the contract suite passed on git {args.release}, below the floor')
            require(missing_option, f'no failing suite line on git {args.release} reports {MISSING_OPTION!r}')
            print(f'SUITE git {args.release}: contract suite fails below the floor; '
                  f'{len(missing_option)} of {len(failed)} failing lines report the missing --no-recurse', flush=True)
        else:
            require(not failed, f'the contract suite failed on the floor git {args.release}: {failed}')


def parity():
    subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)
    require(args.release == FLOOR and args.suite_target == 'test-container',
            'parity runs the shared suites at the Git floor')
    require(args.revision is not None and re.fullmatch(r'[0-9a-f]{40}', args.revision),
            'parity needs the full source commit in --revision')
    with tempfile.TemporaryDirectory(prefix='locks-git-parity-') as scratch:
        selected = build(Path(scratch))
        env = dict(os.environ, PATH=str(selected) + os.pathsep + os.environ['PATH'])
        command = [sys.executable, 'scripts/linux-parity.py', '--revision', args.revision,
                   '--git-profile', 'floor', '--output', args.output or '/work/artifacts/parity-floor',
                   '--implementation', args.implementation]
        if args.schedules:
            command.append('--schedules')
        result = subprocess.run(command, cwd=ROOT, env=env, check=False)
        return result.returncode


if args.operation == 'fetch':
    require(args.revision is None, '--revision applies only to parity')
    require(not args.schedules, '--schedules applies only to parity')
    require(args.suite_target == 'test-container', '--suite-target does not apply to fetch')
    fetch()
elif args.operation == 'parity':
    sys.exit(parity())
else:
    require(args.revision is None, '--revision applies only to parity')
    require(not args.schedules, '--schedules applies only to parity')
    test()
