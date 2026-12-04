#!/usr/bin/env python3
"""The runner keeps its ordinary toolchain build until the provider replaces it.

git-stunts/locks#172 delivers the private bootstrap provider but leaves the
runner path unchanged; git-stunts/locks#93 switches missing or stale images to
the provider and owns the refusal of an ordinary `docker build`. Until then a
missing or stale image is built exactly once with the recipe fingerprint, and
the worker is always created from the verified image ID with `--pull never`.
"""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import hashlib
import importlib.util
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('docker_runner', ROOT / 'scripts/docker-run.py')
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)


class ReachedRuntime(Exception):
    pass


with tempfile.TemporaryDirectory(prefix='locks-bootstrap-') as scratch:
    root = Path(scratch)
    recipe = root / 'scripts/docker/Dockerfile'
    recipe.parent.mkdir(parents=True)
    recipe.write_text('FROM existing-test-input\n')
    fingerprint = hashlib.sha256(recipe.read_bytes()).hexdigest()
    for label, create in ((None, False), ('old-recipe', False), (fingerprint, False), (fingerprint, True)):
        calls = []
        built = []

        def inspect(kind, name):
            calls.append(('inspect', kind, name))
            if kind == 'container':
                if create:
                    return None
                raise ReachedRuntime
            if built:
                return {'Id': 'sha256:built', 'Config': {'Labels': {runner.OWNER: fingerprint}}}
            if label is None:
                return None
            return {'Id': 'sha256:verified', 'Config': {'Labels': {runner.OWNER: label}}}

        def docker(*command, **kwargs):
            if command[:2] == ('docker', 'build'):
                assert label != fingerprint, 'a matching image was rebuilt'
                assert command == ('docker', 'build', '--label', f'{runner.OWNER}={fingerprint}',
                                   '--tag', runner.IMAGE, str(recipe.parent)), command
                built.append(command)
                calls.append(('build',))
                return None
            if create:
                assert command[:4] == ('docker', 'create', '--pull', 'never'), command
                assert command[-1] == 'sha256:verified', command
                calls.append(('create',))
                raise ReachedRuntime
            raise AssertionError(('unaccounted Docker command', command))

        # This is an orchestration test, not a resource measurement. The real
        # guarded worker enforces the test's limits; no Docker socket or host
        # mount is present. Stop at runtime inspection on the reuse path.
        with patch.object(runner, 'ROOT', root), patch.object(runner, 'inspect', inspect), \
             patch.object(runner, 'run', docker), patch.object(runner, 'source_archive', lambda: b''), \
             patch.object(runner.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)):
            try:
                runner.main()
            except ReachedRuntime:
                pass
            else:
                raise AssertionError('runner did not reach the worker stage')
        assert calls[0] == ('inspect', 'image', runner.IMAGE)
        if label == fingerprint:
            assert not built, calls
            assert len(calls) == (3 if create else 2), calls
        else:
            assert len(built) == 1, calls
            assert calls[1:3] == [('build',), ('inspect', 'image', runner.IMAGE)], calls
        print(f'PASS toolchain image path: {label or "missing"}; create={create}', flush=True)
