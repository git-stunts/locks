#!/usr/bin/env python3
"""The provider refuses an unqualified host before it creates anything.

Kernel and host facts come from a synthetic tree; nothing here touches the
worker's real cgroups, loop devices, systemd or Docker.
"""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

from contextlib import ExitStack
import importlib.util
import json
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('preflight_provider', ROOT / 'scripts/docker-ci.py')
provider = importlib.util.module_from_spec(spec)
spec.loader.exec_module(provider)

TOOLS = ('systemd-run', 'systemctl', 'docker', 'dockerd', 'mkfs.ext4', 'mount', 'umount')
HOSTED = {'GITHUB_ACTIONS': 'true', 'RUNNER_ENVIRONMENT': 'github-hosted',
          'SUDO_UID': '1001', 'SUDO_GID': '1001'}


def host(base, missing=None):
    """Build a qualifying synthetic host, then remove one named fact."""
    cgroup = base / 'sys/fs/cgroup'
    own = cgroup / 'runner.slice'
    own.mkdir(parents=True)
    controllers = ['cpuset', 'cpu', 'io', 'memory', 'pids']
    if missing in ('cpu', 'memory', 'pids'):
        controllers.remove(missing)
    if missing != 'cgroup v2':
        (cgroup / 'cgroup.controllers').write_text(' '.join(controllers) + '\n')
    for name in ('cgroup.kill', 'memory.swap.max'):
        if missing != name:
            (own / name).write_text('')
    proc = base / 'proc'
    (proc / 'self').mkdir(parents=True)
    (proc / 'self/cgroup').write_text('0::/runner.slice\n')
    filesystems = ['nodev\tsysfs', '\text4', 'nodev\toverlay']
    if missing in ('ext4', 'overlay'):
        filesystems = [row for row in filesystems if not row.endswith(missing)]
    (proc / 'filesystems').write_text('\n'.join(filesystems) + '\n')
    dev = base / 'dev'
    dev.mkdir()
    if missing != 'loop-control':
        (dev / 'loop-control').write_text('')
    return cgroup, proc, dev


cases = [
    (None, 'qualifying host'),
    ('kernel', 'native Linux'),
    ('root', 'root privileges'),
    ('hosted', 'disposable GitHub-hosted runner'),
    ('owner', 'non-root command owner'),
    ('cgroup v2', 'cgroup v2'),
    ('cpu', 'cgroup v2 controller: cpu'),
    ('memory', 'cgroup v2 controller: memory'),
    ('pids', 'cgroup v2 controller: pids'),
    ('cgroup.kill', 'cgroup.kill'),
    ('memory.swap.max', 'memory.swap.max'),
    ('ext4', 'filesystem: ext4'),
    ('overlay', 'filesystem: overlay'),
    ('loop-control', 'loop device support'),
    ('tool', 'missing bootstrap tool: mkfs.ext4'),
    ('free space', 'needs 69.2 GiB'),
    ('free space one byte short', 'needs 69.2 GiB'),
    ('free space between floors', 'needs 69.2 GiB'),
    ('control', 'prior bootstrap resources exist'),
    ('unit', 'prior bootstrap resources exist'),
    ('slice', 'prior bootstrap resources exist'),
    ('cleanup-failed', 'previous bootstrap cleanup failed'),
    ('cleanup-pending', 'previous bootstrap cleanup failed'),
    ('prior receipt', 'earlier bootstrap receipt'),
    ('bootstrap-daemon.log', 'earlier bootstrap evidence would be overwritten: bootstrap-daemon.log'),
    ('bootstrap-command.log', 'earlier bootstrap evidence would be overwritten: bootstrap-command.log'),
    ('bootstrap-launch.json', 'earlier bootstrap evidence would be overwritten: bootstrap-launch.json'),
]
# The working floor is 50 GiB after the provider's own growth: the 19 GiB
# quota image, the 64 MiB control reserve and the 128 MiB log budget.
REQUIRED = (50 << 30) + (19 << 30) + (64 << 20) + (128 << 20)
assert provider.REQUIRED_FREE_BYTES == REQUIRED, provider.REQUIRED_FREE_BYTES
FREE = {'free space': 49 << 30, 'free space one byte short': REQUIRED - 1,
        'free space between floors': 60 << 30}
for missing, expected in cases:
    with tempfile.TemporaryDirectory(prefix='locks-preflight-') as scratch:
        base = Path(scratch)
        cgroup, proc, dev = host(base, missing)
        control = base / 'tmp/git-locks-ci'
        unit = base / 'run/systemd/system' / provider.SLICE
        slice_path = cgroup / provider.SLICE
        receipts = base / 'checkout/.test-results'
        receipts.mkdir(parents=True)
        if missing == 'control':
            control.mkdir(parents=True)
        if missing == 'unit':
            unit.parent.mkdir(parents=True)
            unit.write_text('someone else')
        if missing == 'slice':
            slice_path.mkdir()
        if missing in ('cleanup-failed', 'cleanup-pending', 'prior receipt'):
            status = 'passed' if missing == 'prior receipt' else missing
            (receipts / 'bootstrap.json').write_text(json.dumps({'status': status}) + '\n')
        if missing and missing.startswith('bootstrap-'):
            (receipts / missing).write_text('earlier evidence\n')
        before = sorted(str(path.relative_to(base)) for path in base.rglob('*'))
        environment = dict(HOSTED)
        if missing == 'hosted':
            environment['RUNNER_ENVIRONMENT'] = 'self-hosted'
        if missing == 'owner':
            environment['SUDO_UID'] = '0'
        which = {tool: '/usr/bin/' + tool for tool in TOOLS if not (missing == 'tool' and tool == 'mkfs.ext4')}
        # A qualifying host has exactly the required free space: the boundary.
        free = FREE.get(missing, REQUIRED)
        created = []

        def forbidden(name):
            def refuse(*args, **kwargs):
                created.append((name, args))
                raise AssertionError('preflight created or ran something: ' + name)
            return refuse

        error = None
        patches = [
            patch.object(provider, 'ROOT', base / 'checkout'), patch.object(provider, 'CONTROL', control),
            patch.object(provider, 'DATA', control / 'data'), patch.object(provider, 'CGROUP_ROOT', cgroup),
            patch.object(provider, 'CGROUP', slice_path), patch.object(provider, 'PROC', proc),
            patch.object(provider, 'DEV', dev), patch.object(provider, 'UNIT_DIRECTORY', unit.parent),
            patch.object(provider.platform, 'system', return_value='Darwin' if missing == 'kernel' else 'Linux'),
            patch.object(provider.os, 'geteuid', return_value=1000 if missing == 'root' else 0),
            patch.object(provider.os, 'environ', environment),
            patch.object(provider.shutil, 'which', side_effect=which.get),
            patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=free)),
            patch.object(provider.subprocess, 'run', forbidden('subprocess.run')),
            patch.object(provider.subprocess, 'Popen', forbidden('subprocess.Popen')),
            patch.object(provider.os, 'fork', forbidden('fork')),
            patch.object(provider.os, 'open', forbidden('os.open')),
            patch.object(provider.Path, 'mkdir', forbidden('mkdir')),
        ]
        with ExitStack() as stack:
            for active in patches:
                stack.enter_context(active)
            try:
                provider.preflight()
            except provider.MissingFeature as caught:
                error = caught
            # The entry point reports the same refusal and never reaches setup.
            with patch.object(provider.sys, 'argv', ['docker-ci.py', '--evidence-run', 'make', 'test']), \
                 patch.object(provider, 'provision', forbidden('provision')):
                code = provider.entry() if missing is not None else None
        after = sorted(str(path.relative_to(base)) for path in base.rglob('*'))
        assert not created, (missing, created)
        assert before == after, (missing, set(before) ^ set(after))
        if missing is None:
            assert error is None, error
        else:
            assert error is not None and expected in str(error), (missing, error)
            assert code == 2, (missing, code)
        print(f'PASS preflight {missing or "accepts"}: {expected}', flush=True)
print(f'Bootstrap preflight: {len(cases)} synthetic cases passed', flush=True)

# A qualifying host still refuses until the evidence run is requested
# explicitly, and it refuses before provisioning anything.
with tempfile.TemporaryDirectory(prefix='locks-preflight-gate-') as scratch:
    base = Path(scratch)
    cgroup, proc, dev = host(base)
    (base / 'checkout/.test-results').mkdir(parents=True)
    calls = []
    with ExitStack() as stack:
        for active in (
                patch.object(provider, 'ROOT', base / 'checkout'),
                patch.object(provider, 'CONTROL', base / 'tmp/git-locks-ci'),
                patch.object(provider, 'CGROUP_ROOT', cgroup), patch.object(provider, 'CGROUP', cgroup / provider.SLICE),
                patch.object(provider, 'PROC', proc), patch.object(provider, 'DEV', dev),
                patch.object(provider, 'UNIT_DIRECTORY', base / 'run/systemd/system'),
                patch.object(provider.platform, 'system', return_value='Linux'),
                patch.object(provider.os, 'geteuid', return_value=0),
                patch.object(provider.os, 'environ', dict(HOSTED)),
                patch.object(provider.shutil, 'which', side_effect=lambda tool: '/usr/bin/' + tool),
                patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)),
                patch.object(provider, 'provision', side_effect=lambda facts, command: calls.append((facts, command)))):
            stack.enter_context(active)
        with patch.object(provider.sys, 'argv', ['docker-ci.py', 'make', 'test']):
            assert provider.entry() == 2 and not calls
        with patch.object(provider.sys, 'argv', ['docker-ci.py', '--evidence-run']):
            assert provider.entry() == 2 and not calls, 'an evidence run needs a command'
        with patch.object(provider.sys, 'argv', ['docker-ci.py', '--evidence-run', 'make', 'test']):
            assert provider.entry() == 0
    assert len(calls) == 1 and calls[0][1] == ['make', 'test'], calls
    assert calls[0][0]['owner'] == (1001, 1001), calls
print('PASS evidence-run gate: default refusal, empty command refusal, explicit run', flush=True)
