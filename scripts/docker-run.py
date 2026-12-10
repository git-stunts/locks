#!/usr/bin/env python3
"""Copy inputs into one bounded, offline Docker worker; never mount the checkout."""

import fcntl
import hashlib
import io
import json
import os
import re
import secrets
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
from contextlib import ExitStack, contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
IMAGE = "git-locks-tests:local"
OWNER = "git-stunts.locks.tests"
SLOTS = "123456789"
PROFILE = "5"
SOURCE_LIMIT = 64 * 1024 * 1024
ARTIFACT_LIMIT = 80 * 1024 * 1024


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def inspect(kind, name):
    result = subprocess.run(["docker", kind, "inspect", name], capture_output=True, text=True, check=False)
    if result.returncode:
        return None
    return json.loads(result.stdout)[0]


def source_archive():
    # Current tracked and nonignored new files, including uncommitted edits.
    # Never copy .git, symlinks, caches, special files, or host configuration.
    git_env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    git_env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull)
    names = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=ROOT, env=git_env
    ).decode().split("\0")
    archive = io.BytesIO()
    total = 0
    with tarfile.open(fileobj=archive, mode="w") as tar:
        for name in sorted(set(names) - {""}):
            relative = Path(name)
            if relative.is_absolute() or any(part in {"..", ".git", "node_modules", "__pycache__", ".test-results"} for part in relative.parts):
                raise RuntimeError(f"unsafe source entry: {name}")
            source = ROOT / relative
            if source.is_symlink() or any(parent.is_symlink() for parent in source.parents if parent != ROOT):
                raise RuntimeError(f"source symlinks are not allowed: {name}")
            if not source.exists():
                continue  # tracked deletion in the candidate
            if not source.is_file():
                raise RuntimeError(f"source entry is not a regular file: {name}")
            total += source.stat().st_size
            if total > SOURCE_LIMIT:
                raise RuntimeError("source snapshot exceeds 64 MiB")
            info = tar.gettarinfo(str(source), arcname="source/" + name)
            info.uid = info.gid = 1000
            info.uname = info.gname = "node"
            with source.open("rb") as stream:
                tar.addfile(info, stream)
    return archive.getvalue()


def signed_source_archive(revision, stage):
    """Read committed blobs and overlay only the verified bundle's flat staging directory."""
    if not re.fullmatch(r'[0-9a-f]{40}', revision) or not re.fullmatch(r'parity-signed\.[A-Za-z0-9_-]+', stage):
        raise RuntimeError("invalid signed parity source selection")
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull, GIT_NO_REPLACE_OBJECTS='1')
    listing = subprocess.check_output(['git', 'ls-tree', '-rlz', revision], cwd=ROOT, env=env)
    entries = []
    total = 0
    for row in listing.split(b'\0'):
        if not row:
            continue
        metadata, name = row.split(b'\t', 1)
        mode, kind, oid, size = metadata.split()
        parts = Path(os.fsdecode(name)).parts
        if (kind != b'blob' or mode not in (b'100644', b'100755') or parts[0] == stage
                or any(part in ('/', '..', '.git', 'node_modules', '__pycache__', '.test-results') for part in parts)):
            raise RuntimeError(f"unsafe committed source entry: {name!r}")
        total += int(size)
        if total > SOURCE_LIMIT:
            raise RuntimeError("source snapshot exceeds 64 MiB")
        entries.append((os.fsdecode(name), int(mode, 8) & 0o777, oid, int(size)))
    records = subprocess.check_output(['git', 'cat-file', '--batch'], cwd=ROOT, env=env,
                                      input=b''.join(oid + b'\n' for _, _, oid, _ in entries))
    archive = io.BytesIO()
    with io.BytesIO(records) as blobs, tarfile.open(fileobj=archive, mode='w') as tar:
        for name, mode, oid, size in entries:
            if blobs.readline().split() != [oid, b'blob', str(size).encode()]:
                raise RuntimeError("invalid committed blob response")
            info = tarfile.TarInfo('source/' + name)
            info.mode, info.size = mode, size
            info.uid = info.gid = 1000
            tar.addfile(info, blobs)
            if blobs.read(1) != b'\n':
                raise RuntimeError("incomplete committed blob response")
        directory = ROOT / '.test-results' / stage
        if directory.is_symlink() or not directory.is_dir():
            raise RuntimeError("signed parity requires a regular staging directory")
        for path in sorted(directory.iterdir()):
            if path.is_symlink() or not path.is_file():
                raise RuntimeError("invalid signed parity staging entry")
            info = tar.gettarinfo(str(path), arcname=f'source/{stage}/{path.name}')
            total += info.size
            if total > SOURCE_LIMIT:
                raise RuntimeError("source snapshot exceeds 64 MiB")
            info.uid = info.gid = 1000
            with path.open('rb') as data:
                tar.addfile(info, data)
    return archive.getvalue()


def worker_recipe(payload):
    with tarfile.open(fileobj=io.BytesIO(payload)) as source:
        return source.extractfile('source/scripts/docker/Dockerfile').read()


def slot_names(environ):
    """Worker container and lock file names for GIT_LOCKS_DOCKER_SLOT.

    Unset keeps the single default worker. A slot 1-9 names one of several
    workers that share a Docker daemon, each with its own container and lock.
    """
    if "GIT_LOCKS_DOCKER_SLOT" not in environ:
        return "git-locks-tests", "git-locks-docker-tests.lock"
    slot = environ["GIT_LOCKS_DOCKER_SLOT"]
    if len(slot) != 1 or slot not in SLOTS:
        raise RuntimeError("GIT_LOCKS_DOCKER_SLOT must be one digit from 1 to 9")
    return f"git-locks-tests-{slot}", f"git-locks-docker-tests-{slot}.lock"


def retained_usage(receipts):
    target = receipts / "artifacts"
    if target.is_symlink():
        raise RuntimeError("retained evidence root is a symbolic link")
    if not target.exists():
        return 0
    total = 0
    for path in (target, *target.rglob('*')):
        entry = path.lstat()
        total += max(4096, ((entry.st_size + 4095) // 4096) * 4096, entry.st_blocks * 512)
    return total


@contextmanager
def evidence_directory(receipts, components, charge=None, protected=()):
    """Walk without following links. With a budget, create and charge missing directories."""
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    current = os.open(receipts, flags)
    try:
        for name in components:
            try:
                child = os.open(name, flags, dir_fd=current)
            except FileNotFoundError:
                if charge is None:
                    yield None
                    return
                charge(4096)
                os.mkdir(name, dir_fd=current)
                child = os.open(name, flags, dir_fd=current)
            os.close(current)
            current = child
            if protected:
                opened = os.fstat(current)
                if (opened.st_dev, opened.st_ino) in protected:
                    raise RuntimeError("cannot export into a retained receipt")
            if charge is None:
                try:
                    marker = os.stat("receipt.json", dir_fd=current, follow_symlinks=False)
                except FileNotFoundError:
                    pass
                else:
                    if not stat.S_ISDIR(marker.st_mode):
                        raise RuntimeError("evidence destination parent contains a retained receipt")
        yield current
    finally:
        os.close(current)


def retained_directories(receipts):
    # Snapshot before extraction: a new receipt can precede its own files in the tar.
    return {
        (directory.st_dev, directory.st_ino)
        for marker in (receipts / "artifacts").rglob("receipt.json")
        if not stat.S_ISDIR(marker.lstat().st_mode)
        for directory in (marker.parent.stat(),)
    }


def retain_evidence(receipts, tar, used, destination=None, staging=None):
    protected = retained_directories(receipts)

    def charge(amount):
        nonlocal used
        if used + amount > ARTIFACT_LIMIT:
            raise RuntimeError("retained evidence exceeds the 80 MiB project limit")
        used += amount

    for member in tar:
        relative = Path(member.name)
        if relative.is_absolute() or '..' in relative.parts or relative.parts[:1] != ('artifacts',):
            raise RuntimeError("unsafe evidence archive path")
        if not (member.isdir() or member.isfile()):
            raise RuntimeError(f"evidence is not new regular data: {relative}")
        if destination is not None:
            if member.isdir() and relative in destination.parents:
                continue
            if relative == destination and member.isdir():
                continue
            if destination not in relative.parents:
                raise RuntimeError(f"unexpected signed evidence outside its destination: {relative}")
            relative = staging / relative.relative_to(destination)
        if member.isfile():
            charge(max(4096, (member.size + 4095) // 4096 * 4096))
        parents = relative.parts if member.isdir() else relative.parts[:-1]
        with evidence_directory(receipts, parents, charge, protected) as directory:
            if member.isfile():
                flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
                fd = os.open(relative.name, flags, 0o666, dir_fd=directory)
                with os.fdopen(fd, 'wb') as output:
                    shutil.copyfileobj(tar.extractfile(member), output)


def export_artifacts(receipts, worker_name, destination=None, verification_sha256=None):
    """Retain explicitly named evidence, never overwrite an earlier receipt."""
    used = retained_usage(receipts)
    with ExitStack() as resources:
        relative = staging = None
        if destination is not None:
            relative = destination.relative_to(receipts)

            def charge_directory(amount):
                nonlocal used
                used += amount
                if used > ARTIFACT_LIMIT:
                    raise RuntimeError("retained evidence exceeds the 80 MiB project limit")

            parent = resources.enter_context(evidence_directory(
                receipts, relative.parent.parts, charge_directory, retained_directories(receipts)))
            charge_directory(4096)
            name = ".signed-export-" + secrets.token_hex(16)
            os.mkdir(name, mode=0o700, dir_fd=parent)
            cleanup = resources.enter_context(ExitStack())
            cleanup.callback(shutil.rmtree, name, dir_fd=parent)
            staging = relative.parent / name
        process = subprocess.Popen(["docker", "exec", worker_name, "tar", "cf", "-", "-C", "/evidence", "artifacts"], stdout=subprocess.PIPE)
        try:
            with process.stdout, tarfile.open(fileobj=process.stdout, mode="r|") as tar:
                retain_evidence(receipts, tar, used, relative, staging)
                while process.stdout.read(65536):
                    pass
            if process.wait():
                raise RuntimeError("could not export container evidence")
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait()

        if destination is not None:
            try:
                marker = os.stat(f"{name}/receipt.json", dir_fd=parent, follow_symlinks=False)
            except FileNotFoundError as exc:
                raise RuntimeError("signed export did not produce a receipt") from exc
            if not stat.S_ISREG(marker.st_mode):
                raise RuntimeError("signed export did not produce a regular receipt")
            if verification_sha256 is not None:
                staged = receipts / staging
                record = (staged / 'signed/verification.json').read_bytes()
                if hashlib.sha256(record).hexdigest() != verification_sha256:
                    raise RuntimeError("exported verification record differs from host verification")
                expected = json.loads(record)
                receipt = json.loads((staged / 'receipt.json').read_bytes())
                if receipt['source']['revision'] != expected['source_commit']:
                    raise RuntimeError("exported receipt revision differs from host verification")
                signature = expected['signature']
                hashes = dict(signature['inventory_sha256'])
                hashes['verification.txt'] = signature['verification_log_sha256']
                hashes['trusted_root.json'] = signature['trusted_root_sha256']
                for filename, checksum in hashes.items():
                    if hashlib.sha256((staged / 'signed' / filename).read_bytes()).hexdigest() != checksum:
                        raise RuntimeError(f"exported {filename} differs from host verification")
                signature['log'] = 'signed/verification.txt'
                expected['inventory_log'] = 'signed/inventory.log'
                matrix = json.loads((staged / 'matrix.json').read_bytes())
                identity = json.loads((staged / 'signed/identity.json').read_bytes())
                if identity != expected or matrix.get('signed_candidate') != expected:
                    raise RuntimeError("exported candidate identity differs from host verification")
                for row in (*matrix['cells'], *matrix.get('schedules', [])):
                    if (row['source_commit'] != expected['source_commit']
                            or row['executables_sha256']['rust'] != expected['sha256']):
                        raise RuntimeError("exported fixture identity differs from host verification")
                for row in matrix['rust_only'].get('cli_fixtures', []):
                    if (row['source_commit'] != expected['source_commit']
                            or row['executable_sha256'] != expected['sha256']):
                        raise RuntimeError("exported renewal fixture identity differs from host verification")
                inventory = {
                    path.relative_to(staged).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
                    for path in staged.rglob('*') if path.is_file() and path != staged / 'receipt.json'
                }
                listed = set()
                for group in (receipt['source'].get('archive', {}), receipt['source']['files'],
                              receipt['scripts'], receipt['artifacts']):
                    for filename, checksum in group.items():
                        if filename not in inventory or inventory[filename] != checksum:
                            raise RuntimeError(f"exported receipt inventory differs for {filename}")
                        listed.add(filename)
                if listed != inventory.keys():
                    raise RuntimeError("exported receipt inventory differs from staged files")
            # The checkout lock serializes publication with every other worker.
            try:
                os.stat(destination.name, dir_fd=parent, follow_symlinks=False)
            except FileNotFoundError:
                pass
            else:
                raise RuntimeError(f"evidence destination already exists: {destination}")
            os.rename(name, destination.name, src_dir_fd=parent, dst_dir_fd=parent)
            cleanup.pop_all()


def finish_export(receipts, worker_name, destination, result_code, host_guard, verification_sha256=None):
    result = {"exit_code": result_code, "host_guard": host_guard}
    try:
        export_artifacts(receipts, worker_name, destination, verification_sha256)
    except Exception:
        result.update(exit_code=2, state="export_failed", workload_exit_code=result_code)
        raise
    finally:
        (receipts / "result.json").write_text(json.dumps(result) + "\n")


def capture_fast_evidence(isolation, log):
    """Send this run's metadata and log to check-fast's private file descriptor."""
    descriptor = os.environ.get("GIT_LOCKS_FAST_EVIDENCE_FD")
    if descriptor is None:
        return
    try:
        fd = int(descriptor)
        if fd < 3:
            raise ValueError("expected a private file descriptor")
        with os.fdopen(fd, "wb") as evidence, log.open("rb") as source:
            evidence.write(json.dumps(isolation).encode("utf-8") + b"\n")
            shutil.copyfileobj(source, evidence)
    except (OSError, ValueError) as error:
        raise RuntimeError(f"could not capture fast-tier evidence: {error}") from error


def main():
    worker_name, lock_name = slot_names(os.environ)
    if shutil.disk_usage(ROOT).free < 50 * 1024**3:
        raise RuntimeError("less than 50 GiB host free space; refusing new test work")
    # flock serializes all checkouts using this project worker (one per slot).
    # It is held through setup, execution, receipt export, and teardown.
    lock_path = Path(tempfile.gettempdir()) / lock_name
    with lock_path.open("a") as lock, ExitStack() as checkout_resources:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise RuntimeError("git-locks Docker worker is busy; wait for its current run") from exc
        receipts = ROOT / ".test-results"
        receipts.mkdir(exist_ok=True)
        # Receipts and the evidence budget belong to the checkout, so a
        # checkout runs one Docker job at a time whichever slot it uses. The
        # lock is released when this process exits.
        checkout_lock = checkout_resources.enter_context((receipts / ".run.lock").open("a"))
        try:
            fcntl.flock(checkout_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as exc:
            raise RuntimeError("this checkout already has a Docker test run in progress; slots share its .test-results") from exc
        command = sys.argv[1:] or ["make", "test-container"]
        signed = command[:1] == ['--signed-source']
        if signed:
            _, revision, stage, *command = command
            if '--output' not in command or command[-1] == '--output':
                raise RuntimeError("signed parity requires an evidence destination")
            output = Path(command[command.index('--output') + 1])
            root = Path('/work/artifacts')
            if root not in output.parents or '..' in output.parts:
                raise RuntimeError("signed parity evidence must be inside /work/artifacts")
            relative = output.relative_to(root)
            if 'receipt.json' in relative.parts:
                raise RuntimeError('evidence destination parent or name uses reserved receipt.json')
            destination = receipts / 'artifacts' / relative
            try:
                with evidence_directory(receipts, destination.parent.relative_to(receipts).parts) as parent:
                    if parent is not None:
                        try:
                            os.stat(destination.name, dir_fd=parent, follow_symlinks=False)
                        except FileNotFoundError:
                            pass
                        else:
                            raise RuntimeError(f"evidence destination already exists: {destination}")
            except OSError as exc:
                raise RuntimeError(f"cannot inspect evidence destination parent for {destination}: {exc}") from exc
        retained = retained_usage(receipts)
        if retained > ARTIFACT_LIMIT - 16 * 1024**2:
            raise RuntimeError("retained evidence leaves less than 16 MiB export reserve; archive owned evidence before running")
        (receipts / "result.json").write_text(json.dumps({"exit_code": None, "state": "preparing"}) + "\n")
        if signed:
            if command.count('--signed-verification-sha256') != 1:
                raise RuntimeError('signed parity requires one host verification digest')
            index = command.index('--signed-verification-sha256') + 1
            if index >= len(command) or not re.fullmatch(r'[0-9a-f]{64}', command[index]):
                raise RuntimeError('signed parity requires a SHA-256 host verification digest')
            verification_sha256 = command[index]
            payload = signed_source_archive(revision, stage)
        else:
            payload = source_archive()
        recipe = worker_recipe(payload)
        fingerprint = hashlib.sha256(recipe).hexdigest()
        image = inspect("image", IMAGE)
        if not image or (image["Config"].get("Labels") or {}).get(OWNER) != fingerprint:
            run("docker", "build", "--label", f"{OWNER}={fingerprint}", "--tag", IMAGE, "-", input=recipe)
            image = inspect("image", IMAGE)
        # Slots share the image tag: another run may retag it at any moment, so
        # this run pins the image by ID from here on.
        if not image or (image["Config"].get("Labels") or {}).get(OWNER) != fingerprint:
            raise RuntimeError(f"{IMAGE} was rebuilt by another run from a different recipe; retry")
        worker = inspect("container", worker_name)
        if worker:
            if (worker["Config"].get("Labels") or {}).get(OWNER) != "1":
                raise RuntimeError(f"refusing to replace unowned container {worker_name}")
            if worker["State"]["Running"]:
                raise RuntimeError(f"{worker_name} is already running; inspect it before restarting")
            if worker["Image"] != image["Id"] or worker["Config"]["Labels"].get(OWNER + ".profile") != PROFILE:
                run("docker", "rm", worker_name)
                worker = None
        if worker is None:
            run("docker", "create", "--name", worker_name, "--label", f"{OWNER}=1", "--label", f"{OWNER}.profile={PROFILE}",
                "--init", "--network", "none", "--read-only", "--ipc", "private", "--shm-size", "16m", "--cpus", "2", "--memory", "2g",
                "--memory-swap", "2g", "--pids-limit", "256", "--cap-drop", "ALL",
                "--security-opt", "no-new-privileges", "--user", "1000:1000",
                "--tmpfs", "/work:rw,exec,nosuid,nodev,size=512m,uid=1000,gid=1000",
                "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=512m,uid=1000,gid=1000",
                "--tmpfs", "/home/node:rw,nosuid,nodev,size=32m,uid=1000,gid=1000",
                "--tmpfs", "/evidence:rw,nosuid,nodev,size=16m,uid=1000,gid=1000",
                "--env", "TMPDIR=/tmp",
                "--log-opt", "max-size=1m", "--log-opt", "max-file=1",
                "--env", "GIT_AUTHOR_NAME=git-locks tests", "--env", "GIT_AUTHOR_EMAIL=tests@example.invalid",
                "--env", "GIT_COMMITTER_NAME=git-locks tests", "--env", "GIT_COMMITTER_EMAIL=tests@example.invalid",
                "--env", "GIT_LOCKS_TEST_REQUIRE_UTF8=1", image["Id"], stdout=subprocess.DEVNULL)
        worker = inspect("container", worker_name)
        if worker["Image"] != image["Id"]:
            raise RuntimeError(f"{worker_name} does not run the inspected image {image['Id']}")
        config = worker["HostConfig"]
        if (worker["Mounts"] or config["Binds"] or config["NetworkMode"] != "none"
                or not config["ReadonlyRootfs"] or config["Privileged"] or not config["Init"]
                or config["Memory"] != 2 * 1024**3 or config["NanoCpus"] != 2 * 10**9
                or config["PidsLimit"] != 256 or config["ShmSize"] != 16 * 1024**2
                or config["IpcMode"] != "private" or config["PidMode"]
                or set(config["Tmpfs"]) != {"/work", "/tmp", "/home/node", "/evidence"}):
            raise RuntimeError("worker isolation or resource configuration differs from the required boundary")
        receipts = ROOT / ".test-results"
        receipts.mkdir(exist_ok=True)
        isolation = {
            "image": image["Id"], "source_archive_sha256": hashlib.sha256(payload).hexdigest(),
            "source_archive_bytes": len(payload), "host_config": config,
            "mounts": worker["Mounts"], "command": command,
        }
        (receipts / "isolation.json").write_text(json.dumps(isolation, indent=2) + "\n")
        run("docker", "start", worker_name, stdout=subprocess.DEVNULL)
        try:
            vm_df = subprocess.check_output(["docker", "exec", worker_name, "df", "-Pk", "/"], text=True)
            vm_free = int(vm_df.splitlines()[-1].split()[3]) * 1024
            if vm_free < 50 * 1024**3:
                raise RuntimeError("less than 50 GiB Docker VM free space; refusing test work")
            run("docker", "exec", "-i", worker_name, "tar", "xf", "-", "-C", "/work", input=payload)
            run("docker", "exec", "-w", "/work/source", worker_name,
                "bash", "scripts/docker-entry.sh")
            run("docker", "exec", worker_name, "mkdir", "/evidence/artifacts")
            run("docker", "exec", worker_name, "ln", "-s", "/evidence/artifacts", "/work/artifacts")
            # The inner runner monitors the VM and quota filesystems. The host
            # separately checks its own filesystem; no host path is mounted.
            process = subprocess.Popen(["docker", "exec", "-e", f"TEST_LOG_BUDGET_BYTES={128 * 1024**2 - retained - 18 * 1024**2}", "-w", "/work/source", worker_name,
                                        "python3", "scripts/docker-exec.py", *command])
            host_guard = False
            while process.poll() is None:
                if shutil.disk_usage(ROOT).free < 50 * 1024**3:
                    host_guard = True
                    pid = subprocess.check_output(["docker", "exec", worker_name, "cat", "/evidence/runner.pid"], text=True).strip()
                    if not pid.isdecimal() or int(pid) < 2:
                        raise RuntimeError("invalid owned workload PID")
                    run("docker", "exec", worker_name, "kill", "-TERM", pid)
                    process.wait(timeout=20)
                    break
                try:
                    process.wait(timeout=1)
                except subprocess.TimeoutExpired:
                    pass
            result_code = 2 if host_guard else process.returncode
            latest_log = receipts / "latest.log"
            with latest_log.open("wb") as log:
                run("docker", "exec", worker_name, "cat", "/evidence/test.log", stdout=log)
            with (receipts / "resources.json").open("wb") as receipt:
                run("docker", "exec", worker_name, "cat", "/evidence/resources.json", stdout=receipt)
            finish_export(receipts, worker_name, destination if signed else None, result_code, host_guard,
                          verification_sha256 if signed else None)
            if result_code == 0:
                # The checkout lock still protects the log from the next runner.
                capture_fast_evidence(isolation, latest_log)
            return result_code
        finally:
            run("docker", "stop", "--time", "5", worker_name, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    if sys.argv[1:2] == ['--signed-source']:
        # The pinned driver runs from private staging; the launcher supplies the checkout as cwd.
        ROOT = Path.cwd().resolve()
    try:
        sys.exit(main())
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(f"Docker test runner: {error}", file=sys.stderr)
        sys.exit(2)
