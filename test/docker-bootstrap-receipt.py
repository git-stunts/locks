#!/usr/bin/env python3
"""Receipt evidence, write-path budgets and guarded stops for the provider.

Cgroup and Docker facts are synthetic files; the stopped workloads are real
local process groups so a stop is observed, not assumed.
"""
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)

import importlib.util
import json
import os
import signal
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('receipt_provider', ROOT / 'scripts/docker-ci.py')
provider = importlib.util.module_from_spec(spec)
spec.loader.exec_module(provider)
checks = 0


def inside(path, parent):
    return Path(path) == parent or parent in Path(path).parents


# Every path a provider command or the private daemon writes is inside a
# counted budget: the quota filesystem or the bounded control directory.
environment = provider.command_environment()
for key in ('TMPDIR', 'DOCKER_TMPDIR', 'HOME', 'DOCKER_CONFIG', 'CARGO_HOME',
            'CARGO_TARGET_DIR', 'XDG_CACHE_HOME'):
    assert inside(environment[key], provider.DATA), (key, environment[key])
assert environment['CARGO_HOME'] != environment['CARGO_TARGET_DIR']
assert environment['CARGO_INCREMENTAL'] == '0'
config = provider.daemon_config()
for key in ('data-root', 'exec-root', 'pidfile'):
    assert inside(config[key], provider.DATA), (key, config[key])
assert config['hosts'] == ['unix://' + str(provider.CONTROL / 'docker.sock')]
budgets = provider.write_budgets()
for path, budget in budgets.items():
    assert budget in ('build', 'control', 'logs'), (path, budget)
    on_quota = inside(path, provider.DATA) or path == provider.CONTROL / 'storage.ext4'
    assert on_quota == (budget == 'build'), (path, budget)
    assert inside(path, provider.CONTROL) or inside(path, provider.ROOT / '.test-results'), path
for path in (environment['CARGO_HOME'], environment['CARGO_TARGET_DIR'], config['data-root']):
    assert budgets[Path(path)] == 'build', path
for name in ('cargo', 'cargo-target', 'cache', 'client', 'tmp', 'home'):
    assert name in provider.USER_DIRECTORIES, name
checks += 1
print('PASS every provider write path has a counted budget, host-side Cargo paths included', flush=True)


def fake_cgroup(base):
    cgroup = base / 'cgroup'
    cgroup.mkdir()
    for name, value in (('cpu.max', '200000 100000'), ('memory.max', str(provider.MEMORY_BYTES)),
                        ('memory.swap.max', '0'), ('pids.max', '2048'), ('cgroup.kill', ''),
                        ('cgroup.events', 'populated 0\n'), ('memory.peak', str(3 << 30)),
                        ('cpu.stat', 'usage_usec 4200000\nuser_usec 4000000\n')):
        (cgroup / name).write_text(value)
    return cgroup


REAL_POPEN = subprocess.Popen  # The stop cases patch Popen for the provider.


def workload():
    return REAL_POPEN([sys.executable, '-c', 'import signal; signal.pause()'],
                      start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


# A guard failure while an owned command runs stops the real process group,
# kills the owned cgroup and is classified for the receipt.
stops = {
    'low-free-space': lambda instance, polls: patch.object(
        provider.shutil, 'disk_usage',
        side_effect=lambda path: SimpleNamespace(free=(70 if len(polls) < 3 else 49) << 30)),
    'quota-breach': lambda instance, polls: patch.object(
        provider, 'quota_filesystem',
        side_effect=lambda data, image: (_ for _ in ()).throw(RuntimeError('build filesystem reserve exhausted'))
        if len(polls) >= 3 else {'device': 1, 'capacity_bytes': 1, 'free_bytes': 1, 'backing_file': 'x'}),
    'timeout': lambda instance, polls: patch.object(
        provider.time, 'monotonic', side_effect=lambda: instance.started + (provider.DEADLINE_SECONDS if len(polls) >= 3 else 0)),
}
for reason, injection in stops.items():
    with tempfile.TemporaryDirectory(prefix='locks-provider-stop-') as scratch:
        base = Path(scratch)
        control = base / 'control'
        control.mkdir()
        cgroup = fake_cgroup(base)
        process = None
        polls = []
        with patch.object(provider, 'ROOT', base), patch.object(provider, 'CONTROL', control), \
             patch.object(provider, 'DATA', control / 'data'), patch.object(provider, 'CGROUP', cgroup), \
             patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)):
            instance = provider.Provider(os.getuid(), os.getgid())
            instance.slice_owned = True
            instance.mounted = reason == 'quota-breach'
            real_observe = instance.observe
            instance.observe = lambda: (polls.append(1), real_observe())[1]

            def launch(invocation, **kwargs):
                global process
                assert invocation[0] == 'systemd-run' and kwargs['start_new_session'], invocation
                process = workload()
                return process
            with injection(instance, polls), patch.object(provider.subprocess, 'Popen', side_effect=launch), \
                 patch.object(provider.time, 'sleep', lambda seconds: None):
                try:
                    instance.command(['docker', 'build', '.'])
                except provider.GuardStop as error:
                    assert error.reason == reason, (reason, error.reason, error)
                    instance.record_failure(error)
                else:
                    raise AssertionError('guard failure did not stop the command: ' + reason)
        assert process.wait() == -signal.SIGKILL, 'owned process group survived'
        assert (cgroup / 'cgroup.kill').read_text() == '1\n', 'owned cgroup was not killed'
        assert instance.failure['reason'] == reason, instance.failure
        checks += 1
        print('PASS guarded stop of a real process group: ' + reason, flush=True)

# INT and TERM become a classified stop so cleanup runs instead of the
# default handler ending the monitor before teardown.
for number in (signal.SIGINT, signal.SIGTERM):
    previous = {name: signal.getsignal(name) for name in (signal.SIGINT, signal.SIGTERM)}
    try:
        provider.install_signal_handlers()
        try:
            # Python runs the handler in this thread at the next bytecode.
            os.kill(os.getpid(), number)
        except provider.GuardStop as error:
            assert error.reason == 'interrupted' and signal.Signals(number).name in str(error), error
        else:
            raise AssertionError('signal was not converted into a guarded stop')
    finally:
        for name, handler in previous.items():
            signal.signal(name, handler)
    checks += 1
    print('PASS signal becomes a guarded stop: ' + signal.Signals(number).name, flush=True)
assert provider.classify(KeyboardInterrupt())['reason'] == 'interrupted'
assert provider.classify(subprocess.CalledProcessError(1, ['docker', 'build']))['reason'] == 'command-failed'
assert provider.classify(RuntimeError('bootstrap watchdog exited'))['reason'] == 'monitor-failure'
checks += 1
print('PASS failure classification for interrupts, command failures and monitor death', flush=True)

# Observation records the processes that actually occupy the owned slice,
# separately for the image build and the test run, plus peak usage.
with tempfile.TemporaryDirectory(prefix='locks-provider-observe-') as scratch:
    base = Path(scratch)
    control = base / 'control'
    control.mkdir()
    cgroup = fake_cgroup(base)
    for relative, pids in ((provider.DAEMON, '10\n'), (provider.COMMAND, '11\n'),
                           ('build-run-a', '20\n21\n'), ('idle', ''), ('nested/inner', '30\n')):
        (cgroup / relative).mkdir(parents=True)
        (cgroup / relative / 'cgroup.procs').write_text(pids)
    with patch.object(provider, 'ROOT', base), patch.object(provider, 'CONTROL', control), \
         patch.object(provider, 'DATA', control / 'data'), patch.object(provider, 'CGROUP', cgroup), \
         patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)):
        instance = provider.Provider(os.getuid(), os.getgid())
        instance.slice_owned = True
        instance.phase = 'build'
        instance.observe()
        (cgroup / 'memory.peak').write_text(str(1 << 30))
        instance.phase = 'test'
        instance.observe()
    evidence = instance.evidence
    assert evidence['owned_cgroups']['build'] == {'build-run-a': 2, 'nested/inner': 1}, evidence
    assert evidence['owned_cgroups']['test'] == evidence['owned_cgroups']['build'], evidence
    assert evidence['peak_memory_bytes'] == 3 << 30, evidence
    assert evidence['cpu_usage_usec'] == 4200000, evidence
    checks += 1
    print('PASS observed owned cgroup membership and peaks', flush=True)

# The final receipt carries every field the privileged acceptance names,
# and a host inventory change fails the run.
for changed in (False, True):
    with tempfile.TemporaryDirectory(prefix='locks-provider-receipt-') as scratch:
        base = Path(scratch)
        control = base / 'control'
        (control / 'data').mkdir(parents=True)
        cgroup = fake_cgroup(base)
        unit = base / 'owned.slice'
        unit.write_text('owned')
        inventories = [{'containers': ['a'], 'volumes': ['v'], 'images': ['i']},
                       {'containers': ['a'], 'volumes': [] if changed else ['v'], 'images': ['i']}]
        calls = []
        with patch.object(provider, 'ROOT', base), patch.object(provider, 'CONTROL', control), \
             patch.object(provider, 'DATA', control / 'data'), patch.object(provider, 'CGROUP', cgroup), \
             patch.object(provider, 'host_inventory', side_effect=lambda: inventories.pop(0)), \
             patch.object(provider.subprocess, 'run', side_effect=lambda command, **kw: (calls.append(command), SimpleNamespace(returncode=0))[1]), \
             patch.object(provider, 'verify_unmounted', return_value=None), \
             patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)):
            instance = provider.Provider(os.getuid(), os.getgid())
            instance.inventory_before = provider.host_inventory()
            instance.control_owned = instance.unit_owned = instance.slice_owned = instance.mounted = True
            instance.unit_file = unit
            instance.evidence.update(image_id='sha256:built', quota_backing_file=str(control / 'storage.ext4'),
                                     daemon_storage_driver='overlay2', daemon_root=str(control / 'data/docker'))
            instance.status = 'passed'
            error = None
            try:
                instance.cleanup()
            except RuntimeError as caught:
                error = caught
        receipt = json.loads((base / '.test-results/bootstrap.json').read_text())
        for key in ('image_id', 'quota_backing_file', 'daemon_storage_driver', 'daemon_root',
                    'owned_cgroups', 'peak_memory_bytes', 'cpu_usage_usec', 'peak_build_bytes'):
            assert key in receipt['evidence'], (key, receipt)
        for key in ('minimum_backing_free_bytes', 'peak_counted_log_bytes', 'limits', 'failure',
                    'host_inventory_before', 'host_inventory_after', 'protocol'):
            assert key in receipt, (key, receipt)
        assert receipt['limits'] == {'build_bytes': 20 << 30, 'runtime_bytes': 4 << 30, 'log_bytes': 128 << 20,
                                     'cpus': 2, 'memory_bytes': 4 << 30, 'swap_bytes': 0,
                                     'minimum_free_bytes': 50 << 30, 'timeout_seconds': provider.DEADLINE_SECONDS}, receipt
        if changed:
            assert error is not None and 'host inventory changed' in str(error), error
            assert receipt['status'] == 'cleanup-failed', receipt
        else:
            assert error is None, error
            assert receipt['status'] == 'passed' and receipt['failure'] is None, receipt
        checks += 1
        print(f'PASS receipt fields and host inventory: changed={changed}', flush=True)

# A failed run records its reason and is never reported as passed.
with tempfile.TemporaryDirectory(prefix='locks-provider-failed-') as scratch:
    base = Path(scratch)
    control = base / 'control'
    control.mkdir()
    with patch.object(provider, 'ROOT', base), patch.object(provider, 'CONTROL', control), \
         patch.object(provider, 'host_inventory', return_value={'containers': [], 'volumes': [], 'images': []}), \
         patch.object(provider.shutil, 'disk_usage', return_value=SimpleNamespace(free=70 << 30)):
        instance = provider.Provider(os.getuid(), os.getgid())
        instance.inventory_before = provider.host_inventory()
        instance.control_owned = True
        instance.record_failure(provider.GuardStop('low-free-space', 'host/Docker backing free space below 50 GiB'))
        instance.cleanup()
    receipt = json.loads((base / '.test-results/bootstrap.json').read_text())
    assert receipt['status'] == 'failed', receipt
    assert receipt['failure'] == {'reason': 'low-free-space', 'detail': 'host/Docker backing free space below 50 GiB'}, receipt
    checks += 1
    print('PASS failed run records its reason', flush=True)
print(f'Bootstrap receipt: {checks} cases passed', flush=True)
