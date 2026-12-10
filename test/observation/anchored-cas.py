#!/usr/bin/env python3
"""Observe one synthetic loose-ref CAS while its store pathname is replaced.

Run with: python3 scripts/docker-run.py python3 test/observation/anchored-cas.py
"""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import json
import os
import tempfile
from contextlib import ExitStack

PARENT = Path('refs/locks')
REF = 'state'
LOCK = 'state.lock'
REF_PATH = str(PARENT / REF)
LOCK_PATH = str(PARENT / LOCK)
OLD = 'a' * 40 + '\n'
NEW = 'b' * 40 + '\n'
STALE = 'c' * 40 + '\n'
OTHER_OWNER = 'd' * 40 + '\n'
DIRECTORY_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
LOCK_FLAGS = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW


def inventory(store):
    def identity(path):
        metadata = path.stat()
        return [metadata.st_dev, metadata.st_ino]

    return {'store_identity': identity(store), 'ref_parent_identity': identity(store / PARENT),
            'files': {str(path.relative_to(store)): path.read_text(encoding='ascii')
                      for path in sorted(store.rglob('*')) if path.is_file()}}


def open_directory(stack, path, parent=None):
    fd = os.open(path, DIRECTORY_FLAGS, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


def held_identity(fd):
    metadata = os.fstat(fd)
    return [metadata.st_dev, metadata.st_ino]


def read_ref(parent):
    fd = os.open(REF, os.O_RDONLY | os.O_NOFOLLOW, dir_fd=parent)
    with os.fdopen(fd, encoding='ascii') as ref:
        return ref.read()


def lock_is_exclusive(parent):
    try:
        second = os.open(LOCK, LOCK_FLAGS, 0o600, dir_fd=parent)
    except FileExistsError:
        return True
    os.close(second)
    return False


def observe(case):
    with tempfile.TemporaryDirectory(prefix='locks-anchored-cas-') as scratch, ExitStack() as descriptors:
        selected = Path(scratch) / 'selected'
        spare = Path(scratch) / 'spare'
        moved = Path(scratch) / 'moved'
        for store in (selected, spare):
            (store / PARENT).mkdir(parents=True)
            (store / REF_PATH).write_text(OLD, encoding='ascii')
        (spare / LOCK_PATH).write_text(OTHER_OWNER, encoding='ascii')
        before = {'original': inventory(selected), 'replacement': inventory(spare)}
        assert before['original']['store_identity'] != before['replacement']['store_identity']

        store_fd = open_directory(descriptors, selected)
        refs_fd = open_directory(descriptors, 'refs', store_fd)
        parent_fd = open_directory(descriptors, 'locks', refs_fd)
        lock = os.open(LOCK, LOCK_FLAGS, 0o600, dir_fd=parent_fd)
        owns_lock = True
        expected = STALE if case == 'stale' else OLD
        try:
            with os.fdopen(lock, 'w', encoding='ascii') as staged:
                assert lock_is_exclusive(parent_fd), 'a second writer opened the same ref lock'
                observed = read_ref(parent_fd)
                if observed == expected:
                    staged.write(NEW)

            # The ref was compared with the lock held. The bump in the
            # namespace is synchronous, before any commit or cleanup.
            selected.rename(moved)
            spare.rename(selected)
            swapped = {'original': inventory(moved), 'replacement': inventory(selected)}
            held = {'store_identity': held_identity(store_fd), 'ref_parent_identity': held_identity(parent_fd)}
            assert held['store_identity'] == swapped['original']['store_identity']
            assert held['ref_parent_identity'] == swapped['original']['ref_parent_identity']
            assert swapped['replacement'] == before['replacement']
            replacement_oid = (selected / REF_PATH).read_text(encoding='ascii')
            assert read_ref(parent_fd) == observed == replacement_oid == OLD

            if observed == expected:
                if case == 'pathname-control':
                    os.replace(selected / LOCK_PATH, selected / REF_PATH)
                else:
                    os.replace(LOCK, REF, src_dir_fd=parent_fd, dst_dir_fd=parent_fd)
                    owns_lock = False
            after_operation = {'original': inventory(moved), 'replacement': inventory(selected)}
        finally:
            if owns_lock:
                os.unlink(LOCK, dir_fd=parent_fd)

        after_cleanup = {'original': inventory(moved), 'replacement': inventory(selected)}
        assert LOCK_PATH not in after_cleanup['original']['files'], 'the owned lock survived cleanup'
        if case == 'pathname-control':
            assert after_operation['original'] == swapped['original'], 'pathname commit changed the opened store'
            assert after_cleanup['original'] == before['original']
            changed = {'store_identity': swapped['replacement']['store_identity'],
                       'ref_parent_identity': swapped['replacement']['ref_parent_identity'],
                       'files': {REF_PATH: OTHER_OWNER}}
            assert after_cleanup['replacement'] == changed, 'pathname control did not select the replacement lock'
        else:
            assert after_cleanup['replacement'] == before['replacement'], 'the replacement store changed'
            if case == 'stale':
                assert after_operation == swapped and after_cleanup['original'] == before['original']
            else:
                committed = {**before['original'], 'files': {REF_PATH: NEW}}
                assert after_operation == after_cleanup and after_cleanup['original'] == committed

        return {'case': case, 'second_open': 'refused', 'expected': expected.strip(),
                'observed': observed.strip(), 'replacement_oid': replacement_oid.strip(), 'held': held,
                'before': before, 'swapped': swapped, 'after_operation': after_operation,
                'after_cleanup': after_cleanup}


def main():
    if not __debug__:
        raise SystemExit('observations require Python assertions')
    receipt = Path(tempfile.mkdtemp(prefix='anchored-cas-', dir='/work/artifacts')) / 'result.json'
    source = hashlib.sha256(Path(__file__).read_bytes()).hexdigest()
    result = {'source_sha256': source, 'cases': []}
    receipt.write_text(json.dumps(result, indent=2) + '\n')
    for case in ('anchored', 'stale', 'pathname-control'):
        try:
            result['cases'].append(observe(case))
        except Exception as error:
            result['failure'] = {'case': case, 'diagnostic': f'{type(error).__name__}: {error}'}
            receipt.write_text(json.dumps(result, indent=2) + '\n')
            raise
        receipt.write_text(json.dumps(result, indent=2) + '\n')
    print('PASS descriptor-relative commit changed only the opened store')
    print('PASS stale expected OID refused and removed only the owned lock')
    print('PASS pathname negative control reached the synthetic replacement')
    print(f'anchored CAS inventories: {receipt}')


if __name__ == '__main__':
    main()
