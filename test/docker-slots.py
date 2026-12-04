#!/usr/bin/env python3
"""GIT_LOCKS_DOCKER_SLOT names one of several workers that can share a Docker daemon."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import importlib.util

spec = importlib.util.spec_from_file_location('docker_run', ROOT / 'scripts/docker-run.py')
docker_run = importlib.util.module_from_spec(spec)
spec.loader.exec_module(docker_run)
checks = 0


def check(condition, detail):
    global checks
    assert condition, detail
    checks += 1


check(docker_run.slot_names({}) == ('git-locks-tests', 'git-locks-docker-tests.lock'), 'unset slot keeps the original names')
for slot in '123456789':
    check(docker_run.slot_names({'GIT_LOCKS_DOCKER_SLOT': slot}) == (f'git-locks-tests-{slot}', f'git-locks-docker-tests-{slot}.lock'), f'slot {slot}')
for bad in ('', '0', '10', 'a', '1 ', '-1', '٣', '../x'):
    try:
        docker_run.slot_names({'GIT_LOCKS_DOCKER_SLOT': bad})
    except RuntimeError as error:
        check('GIT_LOCKS_DOCKER_SLOT' in str(error), f'{bad!r} refusal names the variable')
    else:
        check(False, f'{bad!r} was accepted')

# The script refuses a bad slot before it contacts Docker: a docker stub first
# on PATH records any call.
import os
import tempfile

with tempfile.TemporaryDirectory() as tmp:
    stub = Path(tmp) / 'docker'
    marker = Path(tmp) / 'docker-called'
    stub.write_text(f'#!/bin/sh\ntouch "{marker}"\nexit 99\n')
    stub.chmod(0o755)
    env = dict(os.environ, PATH=f'{tmp}:{os.environ["PATH"]}', GIT_LOCKS_DOCKER_SLOT='0')
    result = subprocess.run(['python3', str(ROOT / 'scripts/docker-run.py'), 'true'], env=env, text=True, capture_output=True,
                            check=False)
    check(result.returncode == 2, f'bad slot exits 2, not {result.returncode}: {result.stderr}')
    check('GIT_LOCKS_DOCKER_SLOT must be one digit from 1 to 9' in result.stderr, f'bad slot message: {result.stderr}')
    check(not marker.exists(), 'a bad slot contacted Docker')

# A checkout holds one Docker run at a time whatever its slot: with the
# checkout lock held, a slotted run refuses before it writes a receipt or
# contacts Docker.
import fcntl
from collections import namedtuple

with tempfile.TemporaryDirectory() as tmp:
    checkout = Path(tmp) / 'checkout'
    receipts = checkout / '.test-results'
    receipts.mkdir(parents=True)
    (receipts / 'result.json').write_text('earlier receipt\n')
    stub = Path(tmp) / 'docker'
    marker = Path(tmp) / 'docker-called'
    stub.write_text(f'#!/bin/sh\ntouch "{marker}"\nexit 99\n')
    stub.chmod(0o755)
    saved = (docker_run.ROOT, docker_run.shutil.disk_usage, tempfile.tempdir, dict(os.environ))
    usage = namedtuple('usage', 'total used free')
    docker_run.ROOT = checkout
    docker_run.shutil.disk_usage = lambda _path: usage(2**50, 0, 2**50)
    tempfile.tempdir = tmp
    os.environ.update(PATH=f'{tmp}:{os.environ["PATH"]}', GIT_LOCKS_DOCKER_SLOT='1')
    with (receipts / '.run.lock').open('a') as held:
        fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            docker_run.main()
        except RuntimeError as error:
            check('this checkout already has a Docker test run in progress' in str(error), f'checkout lock message: {error}')
        else:
            check(False, 'a second run in a locked checkout went ahead')
        finally:
            docker_run.ROOT, docker_run.shutil.disk_usage, tempfile.tempdir = saved[:3]
            os.environ.clear()
            os.environ.update(saved[3])
    check((receipts / 'result.json').read_text() == 'earlier receipt\n', 'the refused run rewrote result.json')
    check(not marker.exists(), 'the refused run contacted Docker')

# Every Docker call in the script names the run's worker, never a module-level
# default that a slot could fail to replace.
source = (ROOT / 'scripts/docker-run.py').read_text()
check('WORKER' not in source, 'scripts/docker-run.py names the worker through a module-level WORKER')
check('image["Id"], stdout=subprocess.DEVNULL)' in source, 'the worker is created from the pinned image ID, not the shared tag')
print(f'Docker slots: {checks} checks passed')
