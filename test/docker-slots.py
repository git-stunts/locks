#!/usr/bin/env python3
"""GIT_LOCKS_DOCKER_SLOT names one of several workers that can share a Docker daemon."""
from pathlib import Path
import subprocess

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
print(f'Docker slots: {checks} checks passed')
