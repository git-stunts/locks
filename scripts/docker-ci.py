#!/usr/bin/env python3
"""Private Docker provisioning for disposable hosted Linux runners.

The provider builds a fresh toolchain image inside a private daemon, a quota
filesystem and an owned cgroup slice, then writes a receipt. It is not wired
into CI. Without `--evidence-run` it refuses after its host preflight; the
refusal stays until a privileged evidence run has produced passing receipts
(git-stunts/locks#172). Every refusal happens before anything is created.
"""
from pathlib import Path
import fcntl
import hashlib
import json
import math
import os
import platform
import select
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
CONTROL = Path('/tmp/git-locks-ci')
DATA = CONTROL / 'data'
SLICE = 'gitlocksci.slice'
CGROUP_ROOT = Path('/sys/fs/cgroup')
CGROUP = CGROUP_ROOT / SLICE
PROC = Path('/proc')
DEV = Path('/dev')
UNIT_DIRECTORY = Path('/run/systemd/system')
HOST_SOCKET = Path('/var/run/docker.sock')
DAEMON = 'gitlockscidaemon.service'
COMMAND = 'gitlockscicommand.service'
IMAGE = 'git-locks-tests:local'
BUILD_BYTES = 19 * 1024**3  # Leave headroom within the aggregate 20 GiB budget.
MEMORY_BYTES = 4 * 1024**3
LOG_BYTES = 128 * 1024**2
FREE_BYTES = 50 * 1024**3
DEADLINE_SECONDS = 1800
CONTROL_BYTES = 64 * 1024**2
# The sparse quota image, control files and logs fill the same backing
# filesystem the 50 GiB floor guards, so the run needs all of them up front.
REQUIRED_FREE_BYTES = FREE_BYTES + BUILD_BYTES + CONTROL_BYTES + LOG_BYTES
EXPORTED = ('bootstrap.json', 'bootstrap-daemon.log', 'bootstrap-command.log', 'bootstrap-launch.json')
TOOLS = ('systemd-run', 'systemctl', 'docker', 'dockerd', 'mkfs.ext4', 'mount', 'umount')
# Directories on the quota filesystem that the unprivileged command owns.
# CARGO_HOME and CARGO_TARGET_DIR point here for host-side commands only;
# they are not forwarded into image build steps or the test worker. Cargo
# writes inside a build step land in image layers on the quota data root;
# Cargo writes in the worker land in its bounded tmpfs mounts.
USER_DIRECTORIES = ('client', 'tmp', 'home', 'cache', 'cargo', 'cargo-target')
# The budgets the acceptance names; the receipt records them beside the peaks.
LIMITS = {'build_bytes': 20 * 1024**3, 'runtime_bytes': 4 * 1024**3, 'log_bytes': LOG_BYTES,
          'cpus': 2, 'memory_bytes': MEMORY_BYTES, 'swap_bytes': 0,
          'minimum_free_bytes': FREE_BYTES, 'timeout_seconds': DEADLINE_SECONDS}
DISABLED = ('provider disabled until a privileged evidence run passes (git-stunts/locks#172); '
            'on an authorized disposable host pass --evidence-run COMMAND')


class MissingFeature(RuntimeError):
    """A host fact the provider requires is absent; nothing was created."""


class GuardStop(RuntimeError):
    """A budget or lifetime guard stopped owned work; `reason` names which."""
    def __init__(self, reason, detail):
        super().__init__(detail)
        self.reason = reason


def classify(error):
    """The failure recorded in the receipt for an exception that ended a run."""
    if isinstance(error, GuardStop):
        reason = error.reason
    elif isinstance(error, KeyboardInterrupt):
        reason = 'interrupted'
    elif isinstance(error, subprocess.TimeoutExpired):
        reason = 'timeout'
    elif isinstance(error, subprocess.CalledProcessError):
        reason = 'command-failed'
    elif isinstance(error, RuntimeError) and str(error).startswith('bootstrap watchdog'):
        reason = 'monitor-failure'
    else:
        reason = 'error'
    return {'reason': reason, 'detail': str(error) or type(error).__name__}


def install_signal_handlers():
    """Turn INT and TERM into a guarded stop so cleanup still runs."""
    def stop(number, _frame):
        raise GuardStop('interrupted', 'received ' + signal.Signals(number).name)
    return {number: signal.signal(number, stop) for number in (signal.SIGINT, signal.SIGTERM)}


def command_environment(mounted=True):
    """Environment for owned commands; every writable path is budgeted."""
    if mounted:
        paths = {'HOME': DATA / 'client', 'DOCKER_CONFIG': DATA / 'client',
                 'TMPDIR': DATA / 'tmp', 'DOCKER_TMPDIR': DATA / 'tmp',
                 'XDG_CACHE_HOME': DATA / 'cache', 'CARGO_HOME': DATA / 'cargo',
                 'CARGO_TARGET_DIR': DATA / 'cargo-target'}
    else:
        # Before the quota mount exists only root formatting and mounting run;
        # their scratch stays in the bounded control directory.
        paths = dict.fromkeys(('HOME', 'DOCKER_CONFIG', 'TMPDIR', 'DOCKER_TMPDIR', 'XDG_CACHE_HOME',
                               'CARGO_HOME', 'CARGO_TARGET_DIR'), CONTROL / 'tmp')
    environment = {key: str(value) for key, value in paths.items()}
    environment.update(PATH=os.environ.get('PATH', '/usr/sbin:/usr/bin:/sbin:/bin'),
                       DOCKER_HOST='unix://' + str(CONTROL / 'docker.sock'), CARGO_INCREMENTAL='0')
    return environment


def write_budgets():
    """Every path the provider, its daemon or its commands write, by budget.

    `build` paths sit on the quota filesystem (or are its backing image);
    `control` paths count against the 64 MiB control reserve; `logs` paths
    count against the 128 MiB aggregate log budget.
    """
    budgets = {CONTROL / 'storage.ext4': 'build', DATA: 'build'}
    for name in ('docker', 'run', 'dockerd.pid', *USER_DIRECTORIES):
        budgets[DATA / name] = 'build'
    for name in ('tmp', 'docker.sock', 'daemon.json', 'launch.json', 'health.json', 'health.pending'):
        budgets[CONTROL / name] = 'control'
    for path in (CONTROL / 'daemon.log', CONTROL / 'command.log', ROOT / '.test-results'):
        budgets[path] = 'logs'
    return budgets


def host_inventory():
    """The host daemon's containers, volumes and images; never modified here."""
    docker = shutil.which('docker')
    if docker is None or not HOST_SOCKET.exists():
        return {'daemon': 'absent'}
    inventory = {}
    for key, arguments in (('containers', ('ps', '--all', '--quiet', '--no-trunc')),
                           ('volumes', ('volume', 'ls', '--quiet')),
                           ('images', ('image', 'ls', '--all', '--quiet', '--no-trunc'))):
        result = subprocess.run([docker, '--host', 'unix://' + str(HOST_SOCKET), *arguments],
                                check=True, capture_output=True, text=True, timeout=30)
        inventory[key] = sorted(set(result.stdout.split()))
    return inventory


def preflight():
    """Refuse an unqualified host by naming what is missing; create nothing."""
    if platform.system() != 'Linux':
        raise MissingFeature('missing kernel feature: native Linux kernel (found ' + platform.system() + ')')
    if os.geteuid() != 0:
        raise MissingFeature('missing privilege: root privileges are required')
    if os.environ.get('GITHUB_ACTIONS') != 'true' or os.environ.get('RUNNER_ENVIRONMENT') != 'github-hosted':
        raise MissingFeature('host is not a disposable GitHub-hosted runner')
    try:
        owner = int(os.environ['SUDO_UID']), int(os.environ['SUDO_GID'])
    except (KeyError, ValueError):
        owner = (0, 0)
    if owner[0] == 0:
        raise MissingFeature('non-root command owner required: run the provider through sudo')
    controllers = CGROUP_ROOT / 'cgroup.controllers'
    if not controllers.is_file():
        raise MissingFeature('missing kernel feature: cgroup v2 unified hierarchy')
    available = controllers.read_text().split()
    for controller in ('cpu', 'memory', 'pids'):
        if controller not in available:
            raise MissingFeature('missing kernel feature: cgroup v2 controller: ' + controller)
    rows = [row[3:] for row in (PROC / 'self/cgroup').read_text().splitlines() if row.startswith('0::')]
    if len(rows) != 1:
        raise MissingFeature('missing kernel feature: cgroup v2 unified hierarchy')
    own = CGROUP_ROOT / rows[0].lstrip('/')
    if not (own / 'cgroup.kill').exists():
        raise MissingFeature('missing kernel feature: cgroup.kill (Linux 5.14 or later)')
    if not (own / 'memory.swap.max').exists():
        raise MissingFeature('missing kernel feature: cgroup v2 swap control (memory.swap.max)')
    filesystems = {row.split()[-1] for row in (PROC / 'filesystems').read_text().splitlines() if row.split()}
    for filesystem in ('ext4', 'overlay'):
        if filesystem not in filesystems:
            raise MissingFeature('missing kernel feature: filesystem: ' + filesystem)
    if not (DEV / 'loop-control').exists():
        raise MissingFeature('missing kernel feature: loop device support (/dev/loop-control)')
    for tool in TOOLS:
        if not shutil.which(tool):
            raise MissingFeature('missing bootstrap tool: ' + tool)
    free = min(shutil.disk_usage(ROOT).free, shutil.disk_usage(CONTROL.parent).free)
    if free < REQUIRED_FREE_BYTES:
        raise MissingFeature('not enough backing free space: the run needs 69.2 GiB so the 19 GiB quota '
                             'image, control reserve and logs fit above the 50 GiB floor; refusing before work')
    if CONTROL.exists() or (UNIT_DIRECTORY / SLICE).exists() or CGROUP.exists():
        raise MissingFeature('prior bootstrap resources exist; inspect their owner before reuse or cleanup')
    receipt = ROOT / '.test-results/bootstrap.json'
    if os.path.lexists(receipt):
        try:
            status = json.loads(receipt.read_text()).get('status')
        except (OSError, ValueError, AttributeError):
            status = 'unreadable'
        if status != 'passed' and status != 'failed':
            raise MissingFeature('previous bootstrap cleanup failed (' + str(status) + '); '
                                 'recover its retained mounted data and archive the receipt first')
        raise MissingFeature('an earlier bootstrap receipt would be overwritten; archive it first')
    for name in EXPORTED[1:]:
        if os.path.lexists(ROOT / '.test-results' / name):
            raise MissingFeature('earlier bootstrap evidence would be overwritten: ' + name + '; archive it first')
    return {'owner': owner, 'free_bytes': free}


class LifetimeGuard:
    """A separate process stops owned work when monitor heartbeats disappear."""
    def __init__(self, stop, timeout=10):
        incoming, outgoing = os.pipe()
        acknowledged, acknowledge = os.pipe()
        self.pid = os.fork()
        if self.pid == 0:
            os.close(outgoing)
            os.close(acknowledged)
            os.setsid()
            code = 0
            try:
                while select.select([incoming], [], [], timeout)[0]:
                    if os.read(incoming, 1) != b'.':
                        break
                    os.write(acknowledge, b'.')
            except BaseException:
                code = 2
            finally:
                try:
                    stop()
                except BaseException:
                    code = 2
                os._exit(code)
        os.close(incoming)
        os.close(acknowledge)
        self.outgoing, self.acknowledged = outgoing, acknowledged

    def pulse(self):
        try:
            os.write(self.outgoing, b'.')
            if not select.select([self.acknowledged], [], [], 2)[0]:
                raise RuntimeError('bootstrap watchdog stopped acknowledging the monitor')
            if os.read(self.acknowledged, 1) != b'.':
                raise RuntimeError('bootstrap watchdog exited')
        except OSError as error:
            raise RuntimeError('bootstrap watchdog pipe failed') from error

    def close(self):
        os.close(self.outgoing)
        os.close(self.acknowledged)
        deadline = time.monotonic() + 5
        while True:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                if status:
                    raise RuntimeError('bootstrap watchdog could not stop owned work')
                return
            if time.monotonic() >= deadline:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                raise RuntimeError('bootstrap watchdog cleanup timed out')
            time.sleep(.01)


def run(command, *, timeout=30, **kwargs):
    return subprocess.run(command, check=True, timeout=timeout, **kwargs)


def daemon_config():
    # data-root does not contain a system containerd image store. Explicitly
    # use classic overlay2 and let this daemon manage its own containerd.
    return {
        'data-root': str(DATA / 'docker'), 'exec-root': str(DATA / 'run'),
        'pidfile': str(DATA / 'dockerd.pid'), 'hosts': ['unix://' + str(CONTROL / 'docker.sock')],
        'storage-driver': 'overlay2', 'features': {'containerd-snapshotter': False},
        'exec-opts': ['native.cgroupdriver=cgroupfs'], 'cgroup-parent': '/' + SLICE,
        'live-restore': False, 'shutdown-timeout': 5,
        'iptables': False, 'ip6tables': False, 'bridge': 'none',
        'ip-forward': False, 'ip-masq': False, 'userland-proxy': False,
        'log-driver': 'json-file', 'log-opts': {'max-size': '1m', 'max-file': '1'},
        'max-concurrent-downloads': 1,
    }


def allocated(directory):
    total = 0
    if directory.exists():
        for path in directory.rglob('*'):
            try:
                if path.is_file() and not path.is_symlink():
                    stat = path.stat()
                    total += max(stat.st_size, stat.st_blocks * 512)
            except FileNotFoundError:
                continue  # The entry was removed after directory discovery.
    return total


def quota_filesystem(data, image):
    """Verify the owned loop filesystem; never infer a quota from free bytes."""
    for path, directory in ((image.parent, True), (data, True), (image, False)):
        metadata = os.lstat(path)
        correct_type = stat.S_ISDIR(metadata.st_mode) if directory else stat.S_ISREG(metadata.st_mode)
        if not correct_type or metadata.st_uid != 0 or metadata.st_mode & 0o022:
            raise RuntimeError('quota path is not a root-owned protected ' + ('directory: ' if directory else 'file: ') + str(path))
        if not directory and (metadata.st_size != BUILD_BYTES or metadata.st_nlink != 1):
            raise RuntimeError('quota backing image size or link count changed')
    if not os.path.ismount(data):
        raise RuntimeError('quota filesystem disappeared')
    device = os.stat(data).st_dev
    if device == os.stat(image).st_dev:
        raise RuntimeError('quota filesystem shares its backing device')
    backing = Path('/sys/dev/block') / f'{os.major(device)}:{os.minor(device)}' / 'loop/backing_file'
    backing_file = backing.read_text().rstrip('\n')
    if backing_file != str(image):
        raise RuntimeError('quota loop device does not use the owned backing image')
    fs = os.statvfs(data)
    if fs.f_frsize <= 0 or fs.f_blocks <= 0 or fs.f_blocks * fs.f_frsize > BUILD_BYTES:
        raise RuntimeError('build filesystem exceeds quota or has invalid geometry')
    available = fs.f_bavail * fs.f_frsize
    if available < 64 * 1024**2:
        raise RuntimeError('build filesystem reserve exhausted')
    return {'device': device, 'capacity_bytes': fs.f_blocks * fs.f_frsize, 'free_bytes': available,
            'backing_file': backing_file}


def process_identity(pid, require_root=True):
    if type(pid) is not int or pid < 2:
        raise RuntimeError('invalid bootstrap monitor PID')
    directory = Path('/proc') / str(pid)
    fields = (directory / 'stat').read_text().rsplit(')', 1)[1].split()
    identities = [line.split()[1:] for line in (directory / 'status').read_text().splitlines()
                  if line.startswith('Uid:')]
    expected_uid = '0' if require_root else '1000'
    if identities != [[expected_uid] * 4] or fields[0] in ('Z', 'X', 'x'):
        raise RuntimeError('bootstrap process is dead or has an unexpected UID')
    return {'pid': pid, 'parent': int(fields[1]), 'started': int(fields[19])}


def monitor_health():
    """Reject stale proof, dead processes, PID reuse, or a different guardian."""
    path = CONTROL / 'health.json'
    metadata = os.lstat(path)
    if (not stat.S_ISREG(metadata.st_mode) or metadata.st_uid != 0
            or metadata.st_mode & 0o022 or metadata.st_nlink != 1 or metadata.st_size > 4096):
        raise RuntimeError('bootstrap health record is not protected')
    proof = json.loads(path.read_text())
    if not isinstance(proof, dict):
        raise RuntimeError('invalid bootstrap health record')
    stamp = proof.get('monotonic')
    if type(stamp) is not float or not math.isfinite(stamp):
        raise RuntimeError('invalid bootstrap health timestamp')
    age = time.monotonic() - stamp
    if type(proof.get('protocol')) is not int or proof['protocol'] != 1 or not 0 <= age <= 5:
        raise RuntimeError('bootstrap health record is stale or unsupported')
    for role in ('monitor', 'watchdog'):
        identity = proof.get(role)
        if (not isinstance(identity, dict) or set(identity) != {'pid', 'parent', 'started'}
                or any(type(value) is not int for value in identity.values())
                or identity['pid'] < 2 or identity['parent'] < 0 or identity['started'] < 1):
            raise RuntimeError('invalid bootstrap process identity')
        if process_identity(identity['pid']) != identity:
            raise RuntimeError('bootstrap monitoring process identity changed')
    if proof['watchdog']['parent'] != proof['monitor']['pid']:
        raise RuntimeError('bootstrap watchdog does not belong to this monitor')
    return proof


def cgroup_limits():
    quota, period = (CGROUP / 'cpu.max').read_text().split()
    if quota == 'max' or not 0 < int(quota) <= 2 * int(period) or int(period) <= 0:
        raise RuntimeError('CPU enforcement missing')
    if (CGROUP / 'memory.max').read_text().strip() != str(MEMORY_BYTES):
        raise RuntimeError('memory enforcement changed')
    if (CGROUP / 'memory.swap.max').read_text().strip() != '0':
        raise RuntimeError('swap enforcement changed')
    processes = (CGROUP / 'pids.max').read_text().strip()
    if processes == 'max' or not 0 < int(processes) <= 2048:
        raise RuntimeError('process-count enforcement missing')
    if not (CGROUP / 'cgroup.kill').is_file():
        raise RuntimeError('owned process-tree cancellation unavailable')


def quota_admission(info, worker_pid):
    """Collect a verified boundary; callers must recheck it while work runs.

    The host runner uses this only for the private bootstrap filesystem.
    """
    if platform.system() != 'Linux':
        raise RuntimeError('bootstrap quota admission requires native Linux')
    if (info.get('DockerRootDir') != str(DATA / 'docker') or info.get('Driver') != 'overlay2'
            or info.get('CgroupDriver') != 'cgroupfs' or info.get('CgroupVersion') != '2'):
        raise RuntimeError('daemon is outside the private bootstrap boundary')
    quota = quota_filesystem(DATA, CONTROL / 'storage.ext4')
    health = monitor_health()
    cgroup_limits()
    free = min(shutil.disk_usage(ROOT).free, shutil.disk_usage(CONTROL).free)
    if free < FREE_BYTES:
        raise RuntimeError('physical backing free space below 50 GiB')
    pidfile = DATA / 'dockerd.pid'
    metadata = os.lstat(pidfile)
    if (not stat.S_ISREG(metadata.st_mode) or metadata.st_uid != 0
            or metadata.st_mode & 0o022 or metadata.st_nlink != 1 or not 0 < metadata.st_size <= 32):
        raise RuntimeError('private daemon PID file is not protected')
    daemon = process_identity(int(pidfile.read_text().strip()))
    worker = process_identity(worker_pid, require_root=False)
    for identity in (daemon, worker):
        groups = (Path('/proc') / str(identity['pid']) / 'cgroup').read_text().splitlines()
        if len(groups) != 1 or not groups[0].startswith('0::'):
            raise RuntimeError('expected unified process cgroup membership')
        membership = groups[0][3:]
        if membership != '/' + SLICE and not membership.startswith('/' + SLICE + '/'):
            raise RuntimeError('daemon or worker escaped the owned cgroup')
    return {'capacity_bytes': quota['capacity_bytes'], 'device': quota['device'],
            'monitor': health['monitor'], 'watchdog': health['watchdog'],
            'daemon': daemon, 'worker': worker, 'backing_free_bytes': free}


def verify_unmounted(directory):
    """Refuse deletion if any mount remains at or below the owned path."""
    target = os.fsencode(directory)
    for byte, escape in ((b'\\', b'\\134'), (b' ', b'\\040'),
                         (b'\t', b'\\011'), (b'\n', b'\\012')):
        target = target.replace(byte, escape)
    rows = Path('/proc/self/mountinfo').read_bytes().splitlines()
    if not rows:
        raise RuntimeError('empty mount table; preserving recovery data')
    for row in rows:
        fields = row.split()
        if len(fields) < 10 or b'-' not in fields[6:]:
            raise RuntimeError('invalid mount table; preserving recovery data')
        if fields[4] == target or fields[4].startswith(target + b'/'):
            raise RuntimeError('owned mounts remain; preserving recovery data')


def collected_unit(unit):
    """An unloaded transient unit needs no stop; failed queries prove nothing."""
    result = subprocess.run(['systemctl', 'show', '--all', '--no-pager',
                             '--property=LoadState,ActiveState,Job', unit],
                            check=False, capture_output=True, text=True, timeout=5)
    # --all keeps the empty Job= property. Exact rows also reject duplicates,
    # missing properties, active units and outstanding systemd jobs.
    return result.returncode == 0 and sorted(result.stdout.splitlines()) == [
        'ActiveState=inactive', 'Job=', 'LoadState=not-found']


class Provider:
    def __init__(self, uid, gid, command=None):
        self.uid, self.gid = uid, gid
        self.command_line = list(command or [])
        self.started = time.monotonic()
        self.mounted = False
        self.slice_owned = False
        self.unit_owned = False
        self.control_owned = False
        self.watchdog = None
        self.minimum_free = shutil.disk_usage(ROOT).free
        self.peak_logs = 0
        self.phase = 'setup'
        self.failure = None
        self.inventory_before = None
        # Facts the privileged acceptance requires; None until observed.
        self.evidence = {'image_id': None, 'quota_backing_file': None, 'daemon_storage_driver': None,
                         'daemon_root': None, 'owned_cgroups': {}, 'peak_memory_bytes': None,
                         'cpu_usage_usec': None, 'peak_build_bytes': None}
        self.unit_file = UNIT_DIRECTORY / SLICE
        self.receipt = ROOT / '.test-results/bootstrap.json'
        self.docker = [shutil.which('docker'), '--host', 'unix://' + str(CONTROL / 'docker.sock'),
                       '--config', str(DATA / 'client')]

    def record_failure(self, error):
        if self.failure is None:
            self.failure = classify(error)

    def observe(self):
        """Record which owned cgroups hold processes in this phase, and peaks."""
        if not self.slice_owned or not CGROUP.is_dir():
            return
        owned = self.evidence['owned_cgroups'].setdefault(self.phase, {})
        for procs in sorted(CGROUP.rglob('cgroup.procs')):
            relative = procs.parent.relative_to(CGROUP)
            if not relative.parts or relative.parts[0] in (DAEMON, COMMAND):
                continue  # The daemon and the client are not build or test work.
            try:
                count = len(procs.read_text().split())
            except FileNotFoundError:
                continue  # The container exited after discovery.
            if count:
                owned[str(relative)] = max(owned.get(str(relative), 0), count)
        for name, key in (('memory.peak', 'peak_memory_bytes'), ('memory.current', 'peak_memory_bytes')):
            path = CGROUP / name
            if path.is_file():
                value = int(path.read_text().split()[0])
                self.evidence[key] = max(self.evidence[key] or 0, value)
                break
        stat_path = CGROUP / 'cpu.stat'
        if stat_path.is_file():
            for row in stat_path.read_text().splitlines():
                fields = row.split()
                if fields[:1] == ['usage_usec']:
                    self.evidence['cpu_usage_usec'] = max(self.evidence['cpu_usage_usec'] or 0, int(fields[1]))

    def guard(self):
        if self.watchdog is not None:
            try:
                self.watchdog.pulse()
            except RuntimeError as error:
                raise GuardStop('monitor-failure', str(error)) from None
        self.observe()
        free = min(shutil.disk_usage(ROOT).free, shutil.disk_usage(CONTROL).free)
        self.minimum_free = min(self.minimum_free, free)
        if free < FREE_BYTES:
            raise GuardStop('low-free-space', 'host/Docker backing free space below 50 GiB')
        if time.monotonic() - self.started >= DEADLINE_SECONDS:
            raise GuardStop('timeout', 'bootstrap and test deadline exceeded')
        image = CONTROL / 'storage.ext4'
        if image.exists() and image.stat().st_size != BUILD_BYTES:
            raise GuardStop('quota-breach', 'bootstrap image size changed')
        control_bytes = 0
        if CONTROL.exists():
            for path in CONTROL.iterdir():
                if path.name in ('data', 'storage.ext4') or path.is_symlink():
                    continue
                try:
                    if path.is_dir():
                        control_bytes += allocated(path)
                    elif path.is_file():
                        control_bytes += max(path.stat().st_size, path.stat().st_blocks * 512)
                except FileNotFoundError:
                    continue  # The entry was removed after directory discovery.
        if control_bytes > CONTROL_BYTES:
            raise GuardStop('quota-breach', 'bootstrap control/output reserve exhausted')
        if self.slice_owned:
            try:
                cgroup_limits()
            except RuntimeError as error:
                raise GuardStop('limit-changed', str(error)) from None
        if self.mounted:
            try:
                quota = quota_filesystem(DATA, CONTROL / 'storage.ext4')
            except RuntimeError as error:
                raise GuardStop('quota-breach', str(error)) from None
            self.evidence['quota_backing_file'] = quota['backing_file']
            used = quota['capacity_bytes'] - quota['free_bytes']
            self.evidence['peak_build_bytes'] = max(self.evidence['peak_build_bytes'] or 0, used)
        logs = allocated(ROOT / '.test-results')
        for path in (CONTROL / 'daemon.log', CONTROL / 'command.log'):
            try:
                if path.exists():
                    size = path.stat().st_size
                    if size > 16 * 1024**2:
                        raise GuardStop('quota-breach', 'bootstrap log exceeded 16 MiB')
                    logs += 2 * size  # Reserve the receipt copy before exporting it.
            except FileNotFoundError:
                continue  # The entry was removed after directory discovery.
        for path in (DATA / 'docker/containers').glob('*/*-json.log'):
            try:
                logs += path.stat().st_size
            except FileNotFoundError:
                continue  # The entry was removed after directory discovery.
        self.peak_logs = max(self.peak_logs, logs)
        # Reserve space for the ordinary worker's 16 MiB live log/evidence tmpfs.
        if logs > LOG_BYTES - 20 * 1024**2:
            raise GuardStop('quota-breach', 'aggregate log reserve exhausted')
        if self.mounted and self.watchdog is not None:
            # Publish only after every resource check and watchdog acknowledgement.
            # Readers must still verify quota identity and physical backing space.
            proof = {'protocol': 1, 'monotonic': time.monotonic(),
                     'monitor': process_identity(os.getpid()),
                     'watchdog': process_identity(self.watchdog.pid)}
            temporary = CONTROL / 'health.pending'
            descriptor = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
            with os.fdopen(descriptor, 'w') as output:
                output.write(json.dumps(proof) + '\n')
            os.replace(temporary, CONTROL / 'health.json')

    def command(self, command, user=False):
        self.guard()
        invocation = ['systemd-run', '--quiet', '--wait', '--pipe', '--collect',
                      '--unit', COMMAND, '--slice', SLICE,
                      '--property=KillMode=control-group', '--property=TimeoutStopSec=5',
                      '--property=RuntimeMaxSec=1800', '--working-directory', str(ROOT)]
        if user:
            invocation += ['--uid', str(self.uid), '--gid', str(self.gid)]
        environment = command_environment(self.mounted)
        invocation += ['--setenv=' + key + '=' + value for key, value in environment.items()]
        invocation += ['--', *command]
        with (CONTROL / 'command.log').open('ab') as output:
            process = subprocess.Popen(invocation, stdout=output, stderr=subprocess.STDOUT,
                                       start_new_session=True)
            try:
                while process.poll() is None:
                    self.guard()
                    time.sleep(.25)
                self.guard()
                if process.returncode:
                    raise subprocess.CalledProcessError(process.returncode, command)
            finally:
                if process.poll() is None:
                    self.kill_owned()
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()

    def kill_owned(self):
        if self.slice_owned and (CGROUP / 'cgroup.kill').exists():
            (CGROUP / 'cgroup.kill').write_text('1\n')

    def setup(self):
        if CONTROL.exists() or self.unit_file.exists() or CGROUP.exists():
            raise RuntimeError('prior bootstrap resources exist; inspect their owner before reuse or cleanup')
        CONTROL.mkdir(mode=0o711)
        self.control_owned = True
        (CONTROL / 'tmp').mkdir(mode=0o700)
        with self.unit_file.open('x') as unit:
            self.unit_owned = True
            unit.write('[Unit]\nDescription=Owned git-locks CI resources\n'
                       '[Slice]\nCPUQuota=200%\nCPUQuotaPeriodSec=100ms\n'
                       'MemoryMax=4G\nMemorySwapMax=0\nTasksMax=2048\n')
        run(['systemctl', 'daemon-reload'])
        # Activation can create a cgroup even if systemctl later reports an
        # error. From this point cleanup owns that newly declared slice.
        self.slice_owned = True
        run(['systemctl', 'start', SLICE])
        self.guard()
        (CONTROL / 'launch.json').write_text(json.dumps({
            'phase': 'before filesystem formatting',
            'control': str(CONTROL), 'filesystem_image': str(CONTROL / 'storage.ext4'),
            'quota_mount': str(DATA), 'daemon_config': daemon_config(),
            'slice': str(CGROUP), 'memory_bytes': MEMORY_BYTES, 'cpus': 2,
            'build_filesystem_bytes': BUILD_BYTES, 'control_bytes_limit': CONTROL_BYTES,
            'runtime_bytes_limit': 4 * 1024**3, 'logs_bytes_limit': LOG_BYTES,
            'timeout_seconds': DEADLINE_SECONDS, 'backing_free_bytes': self.minimum_free,
            'cancellation': 'independent pipe watchdog, then cgroup.kill for all owned descendants',
            'status': 'evidence run; this contract is not execution evidence until the receipt passes',
        }, indent=2) + '\n')
        self.watchdog = LifetimeGuard(self.kill_owned)
        self.guard()
        image = CONTROL / 'storage.ext4'
        with image.open('xb') as output:
            output.truncate(BUILD_BYTES)
        self.command(['mkfs.ext4', '-q', '-F', '-m', '0', str(image)])
        DATA.mkdir()
        try:
            self.command(['mount', '-o', 'loop,nosuid,nodev', str(image), str(DATA)])
        finally:
            # A mount can complete before a later command/monitor failure.
            self.mounted = os.path.ismount(DATA)
        self.guard()
        for name in USER_DIRECTORIES:
            path = DATA / name
            path.mkdir(mode=0o700)
            os.chown(path, self.uid, self.gid)
        config = CONTROL / 'daemon.json'
        config.write_text(json.dumps(daemon_config()) + '\n')
        run(['systemd-run', '--quiet', '--unit', DAEMON, '--slice', SLICE,
             '--property=Delegate=yes', '--property=KillMode=control-group',
             '--property=TimeoutStopSec=5', '--property=RuntimeMaxSec=1800',
             '--property=StandardOutput=append:' + str(CONTROL / 'daemon.log'),
             '--property=StandardError=append:' + str(CONTROL / 'daemon.log'),
             '--setenv=DOCKER_TMPDIR=' + str(DATA / 'tmp'),
             '--setenv=TMPDIR=' + str(DATA / 'tmp'), '--setenv=HOME=' + str(DATA / 'home'),
             '--', shutil.which('dockerd'), '--config-file', str(config)])
        ready_deadline = time.monotonic() + 45
        while True:
            self.guard()
            result = subprocess.run([*self.docker, 'info', '--format', '{{json .}}'],
                                    capture_output=True, timeout=5)
            if result.returncode == 0:
                info = json.loads(result.stdout)
                self.evidence.update(daemon_storage_driver=info.get('Driver'), daemon_root=info.get('DockerRootDir'))
                if info['DockerRootDir'] != str(DATA / 'docker') or info['Driver'] != 'overlay2':
                    raise RuntimeError('Docker storage escaped the owned quota boundary')
                if info['CgroupDriver'] != 'cgroupfs' or info['CgroupVersion'] != '2':
                    raise RuntimeError('Docker cgroup boundary differs')
                break
            if time.monotonic() >= ready_deadline:
                raise RuntimeError('private Docker daemon did not become ready')
            time.sleep(.25)
        os.chown(CONTROL / 'docker.sock', self.uid, self.gid)
        (CONTROL / 'docker.sock').chmod(0o600)

    def cleanup(self):
        if not self.control_owned:
            return  # Setup refused pre-existing resources; none belong to us.
        errors = []
        collected = []
        safe_to_unmount = True
        try:
            self.kill_owned()
        except OSError as error:
            errors.append('cgroup kill: ' + str(error))
        if self.slice_owned:
            for unit in (COMMAND, DAEMON, SLICE):
                try:
                    result = subprocess.run(['systemctl', 'stop', unit], timeout=20, check=False,
                                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    if result.returncode:
                        if unit in (COMMAND, DAEMON) and collected_unit(unit):
                            collected.append(unit)
                        else:
                            errors.append('stop ' + unit + ': exit ' + str(result.returncode))
                except (OSError, subprocess.SubprocessError) as error:
                    errors.append('stop ' + unit + ': ' + str(error))
        if self.watchdog is not None:
            try:
                self.watchdog.close()
                self.watchdog = None
            except (OSError, RuntimeError) as error:
                errors.append('watchdog cleanup: ' + str(error))
                safe_to_unmount = False
        if self.slice_owned:
            try:
                if CGROUP.exists():
                    rows = [line.split() for line in (CGROUP / 'cgroup.events').read_text().splitlines()]
                    populated = [row for row in rows if row and row[0] == 'populated']
                    if populated != [['populated', '0']]:
                        raise RuntimeError('owned processes remain or cgroup state is invalid')
            except (OSError, RuntimeError) as error:
                errors.append('process verification: ' + str(error))
                safe_to_unmount = False
        inventory_after = None
        if self.inventory_before is not None:
            # The provider only uses its private daemon. A change in the host
            # daemon's containers, volumes or images fails the run.
            try:
                inventory_after = host_inventory()
                if inventory_after != self.inventory_before:
                    errors.append('host inventory changed during the bootstrap run')
            except (OSError, subprocess.SubprocessError) as error:
                errors.append('host inventory: ' + str(error))
        exported = False
        receipt_owned = False
        cleanup_complete = False
        report = {
            'protocol': 1, 'status': 'cleanup-pending', 'command': self.command_line,
            'limits': LIMITS, 'build_filesystem_bytes': BUILD_BYTES, 'memory_bytes': MEMORY_BYTES,
            'cpus': 2, 'timeout_seconds': DEADLINE_SECONDS,
            'minimum_backing_free_bytes': self.minimum_free, 'peak_counted_log_bytes': self.peak_logs,
            'evidence': self.evidence, 'failure': self.failure,
            'host_inventory_before': self.inventory_before, 'host_inventory_after': inventory_after,
            'cleanup_errors': errors, 'processes_stopped': safe_to_unmount,
            'collected_units': collected, 'cleanup_complete': False,
        }
        try:
            self.receipt.parent.mkdir(exist_ok=True)
            with self.receipt.open('x') as output:
                receipt_owned = True
                output.write(json.dumps(report, indent=2) + '\n')
                output.flush()
                os.fsync(output.fileno())
            os.chown(self.receipt, self.uid, self.gid)
            for name in ('daemon.log', 'command.log', 'launch.json'):
                source = CONTROL / name
                if source.exists():
                    target = self.receipt.parent / ('bootstrap-' + name)
                    if target.exists():
                        raise RuntimeError('refusing to overwrite earlier bootstrap evidence')
                    shutil.copyfile(source, target)
                    os.chown(target, self.uid, self.gid)
            exported = True
        except Exception as error:
            errors.append('evidence export: ' + str(error))
            raise
        finally:
            try:
                # Preserve mounted data unless process shutdown is confirmed.
                if safe_to_unmount:
                    if self.mounted:
                        run(['umount', '--recursive', '--', str(DATA)], timeout=30)
                        verify_unmounted(DATA)
                        self.mounted = False
                    if self.unit_owned:
                        self.unit_file.unlink()
                        run(['systemctl', 'daemon-reload'])
                    if exported:
                        shutil.rmtree(CONTROL)
                        cleanup_complete = True
            except Exception as error:
                errors.append('resource teardown: ' + str(error))
                raise
            finally:
                if receipt_owned:
                    final = getattr(self, 'status', 'incomplete')
                    if errors:
                        final = 'cleanup-failed'
                    elif self.failure is not None:
                        final = 'failed'
                    report.update(status=final, failure=self.failure,
                                  cleanup_complete=cleanup_complete, mounted_data_retained=self.mounted)
                    # Keep the pending receipt intact if final serialization or
                    # publication fails. Never overwrite a prior run's receipt.
                    temporary = None
                    try:
                        with tempfile.NamedTemporaryFile(mode='w', dir=self.receipt.parent,
                                                         prefix='.bootstrap-final-', delete=False) as output:
                            temporary = Path(output.name)
                            output.write(json.dumps(report, indent=2) + '\n')
                            output.flush()
                            os.fsync(output.fileno())
                            os.fchown(output.fileno(), self.uid, self.gid)
                        os.replace(temporary, self.receipt)
                    finally:
                        if temporary is not None:
                            temporary.unlink(missing_ok=True)
        if errors:
            raise RuntimeError('bootstrap cleanup failed: ' + '; '.join(errors))



def provision(facts, command):
    """Build a fresh image and run `command` inside the owned boundary."""
    uid, gid = facts['owner']
    descriptor = os.open('/run/lock/git-locks-ci.lock', os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    with os.fdopen(descriptor, 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        provider = Provider(uid, gid, command)
        provider.inventory_before = host_inventory()
        install_signal_handlers()
        try:
            try:
                provider.setup()
                recipe = ROOT / 'scripts/docker/Dockerfile'
                fingerprint = hashlib.sha256(recipe.read_bytes()).hexdigest()
                provider.phase = 'build'
                provider.command([*provider.docker, 'build', '--network', 'host',
                                  '--cgroup-parent', '/' + SLICE, '--label', 'git-stunts.locks.tests=' + fingerprint,
                                  '--tag', IMAGE, str(recipe.parent)], user=True)
                result = run([*provider.docker, 'image', 'inspect', '--format', '{{.Id}}', IMAGE],
                             capture_output=True, text=True)
                provider.evidence['image_id'] = result.stdout.strip()
                provider.phase = 'test'
                provider.command([sys.executable, str(ROOT / 'scripts/docker-run.py'), *command], user=True)
                provider.status = 'passed'
            except BaseException as error:
                provider.record_failure(error)
                raise
        finally:
            # A second INT or TERM must not abort teardown halfway.
            for number in (signal.SIGINT, signal.SIGTERM):
                signal.signal(number, signal.SIG_IGN)
            provider.cleanup()


def entry():
    """Preflight first, then refuse unless an evidence run was requested."""
    arguments = sys.argv[1:]
    evidence_run = arguments[:1] == ['--evidence-run']
    command = arguments[1:] if evidence_run else arguments
    try:
        facts = preflight()
        if not evidence_run:
            raise RuntimeError(DISABLED)
        if not command:
            raise RuntimeError('an evidence run needs the command to run in the private worker')
        provision(facts, command)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        print('Docker CI provisioning: ' + str(error), file=sys.stderr)
        return 2
    return 0


if __name__ == '__main__':
    sys.exit(entry())
