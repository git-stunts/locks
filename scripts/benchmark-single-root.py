#!/usr/bin/env python3
"""Measure single-root Bash operations in a bounded isolated Docker worker."""

import argparse
import concurrent.futures
import ctypes
import hashlib
import itertools
import json
import mmap
import os
import random
import shutil
import signal
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROGRAM = ROOT / "bin/git-locks"
CASE_TYPES = ("scan", "disjoint", "overlap", "prefix", "family", "semaphore")
READ_CASES = ("scan", "check", "doctor")
AVAILABLE_CASES = (*CASE_TYPES, "check", "doctor", "release")
ROOT_REF = "refs/locks/state"
WRITERS = 16
SEED = 912026
MINCORE = ctypes.CDLL(None, use_errno=True).mincore
MINCORE.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_ubyte))
MINCORE.restype = ctypes.c_int


def git(*args):
    return subprocess.run(["git", *args], text=True, capture_output=True, check=True).stdout


def metrics(store):
    objects = [path for path in (store / "objects").glob("*/*") if path.is_file()]
    return {"objects": len(objects), "object_bytes": sum(path.stat().st_size for path in objects)}


def run_command(program, env, args):
    started = time.perf_counter_ns()
    result = subprocess.run([program, *args], env=env, text=True, capture_output=True, check=False, timeout=20)
    elapsed = time.perf_counter_ns() - started
    events = [json.loads(line) for line in (result.stdout + result.stderr).splitlines()]
    return {"args": list(args), "elapsed_ns": elapsed, "exit": result.returncode, "events": events}


def must(program, env, *args):
    row = run_command(program, env, args)
    assert row["exit"] == 0, row


def command(workload, worker):
    job = f"sample-{worker}"
    if workload == "scan":
        return ("list", "--no-init")
    if workload == "check":
        return ("check", "seed-0000.md")
    if workload == "doctor":
        return ("doctor",)
    if workload == "release":
        return ("release", "--job", job)
    if workload == "semaphore":
        return ("sem", "acquire", "gpu", "--job", job, "--holder", "pilot")
    base = ("claim", "--job", job, "--holder", "pilot")
    if workload == "family":
        return (*base, "--parent", "parent", f"family/item-{worker}")
    if workload == "overlap":
        return (*base, "shared/one")
    if workload == "prefix":
        return (*base, "shared/" if worker == 0 else f"shared/item-{worker}")
    return (*base, f"disjoint/item-{worker}")


def store_git(store, *args, data=None):
    return subprocess.run(
        ["git", f"--git-dir={store}", *args], input=data, text=True, capture_output=True, check=True, timeout=30
    ).stdout.strip()


def environment(store):
    return dict(os.environ, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS="1", GIT_LOCKS_NOW="1000000")


def plain_path(number):
    return f"seed-{number:04d}.md"


def bulk_root(store, inputs, size, generation):
    inputs.mkdir()
    record_paths = []
    for number in range(size):
        record = inputs / f"{number:04d}"
        record.write_text(
            f"schema: git-locks/1\njob: seed-{number:04d}\nholder: pilot\n"
            f"claimed: 1000000\nexpires: 1014400\nfamily: 0\n"
            f"acquisition: fixture-{generation}-{number:04d}\npaths:\n{plain_path(number)}\n"
        )
        record_paths.append(str(record))
    objects = store_git(store, "hash-object", "-w", "--stdin-paths", data="\n".join(record_paths) + "\n").splitlines()
    assert len(objects) == size and all(len(oid) == 40 for oid in objects)
    jobs = []
    paths = []
    for number, oid in enumerate(objects):
        path = plain_path(number).encode()
        path_oid = hashlib.sha1(f"blob {len(path)}\0".encode() + path, usedforsecurity=False).hexdigest()
        jobs.append(f"100644 blob {oid}\tseed-{number:04d}\n")
        paths.append(f"100644 blob {oid}\t{path_oid}\n")
    children = {
        "jobs": store_git(store, "mktree", data="".join(jobs)),
        "paths": store_git(store, "mktree", data="".join(paths)),
    }
    root = store_git(store, "mktree", data="".join(f"040000 tree {oid}\t{name}\n" for name, oid in children.items()))
    store_git(store, "update-ref", ROOT_REF, root)
    return root


def resident(path, action=None):
    with path.open("rb") as stream:
        if action == "warm":
            stream.read()
        elif action == "cold":
            os.fsync(stream.fileno())
            os.posix_fadvise(stream.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
        length = path.stat().st_size
        pages = (length + mmap.PAGESIZE - 1) // mmap.PAGESIZE
        with mmap.mmap(stream.fileno(), length, access=mmap.ACCESS_COPY) as mapping:
            view = ctypes.c_char.from_buffer(mapping)
            counts = (ctypes.c_ubyte * pages)()
            error = MINCORE(ctypes.addressof(view), length, counts)
            del view
            if error:
                raise OSError(ctypes.get_errno(), "mincore failed")
            return sum(bool(value & 1) for value in counts), pages


def cgroup_sample():
    return {
        "at_ns": time.monotonic_ns(),
        "memory_bytes": int(Path("/sys/fs/cgroup/memory.current").read_text()),
        "memory_events": dict(line.split() for line in Path("/sys/fs/cgroup/memory.events").read_text().splitlines()),
        "pids": int(Path("/sys/fs/cgroup/pids.current").read_text()),
        "cpu": dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines()),
    }


def outcome(workload, size, store, program, writers=WRITERS, cache_check=None, trace=None):
    env = environment(store)
    if workload == "family":
        must(program, env, "claim", "--job", "parent", "--holder", "pilot", "parent-control.md")
    if workload == "semaphore":
        must(program, env, "sem", "create", "gpu", "--capacity", "1")
    if workload == "release":
        for worker in range(writers):
            must(program, env, "claim", "--job", f"sample-{worker}", "--holder", "pilot", f"release-{worker}.md")
    objects = metrics(store)
    barrier = threading.Barrier(writers)
    done = threading.Event()
    cache_result = cache_check(store) if cache_check else None
    samples = [cgroup_sample()]

    def sample():
        while not done.wait(0.125):
            samples.append(cgroup_sample())

    def run_operation(index):
        args = command(workload, index)
        barrier.wait(timeout=10)
        trial_env = trace(env, index) if trace else env
        start = time.perf_counter_ns()
        with subprocess.Popen(
            [program, *args], env=trial_env, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True
        ) as proc:
            try:
                stdout, stderr = proc.communicate(timeout=90)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.communicate()
                return {"worker": index, "elapsed_ns": time.perf_counter_ns() - start, "error": "operation exceeded 90 seconds"}
        elapsed = time.perf_counter_ns() - start
        text = (stdout + stderr).splitlines()
        lines = [json.loads(line) for line in text]
        return {
            "worker": index,
            "elapsed_ns": elapsed,
            "exit": proc.returncode,
            "event_count": len(lines),
            "first_event": lines[0] if lines else None,
        }

    watcher = threading.Thread(target=sample)
    watcher.start()
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=writers) as pool:
            rows = list(pool.map(run_operation, range(writers)))
    finally:
        done.set()
        watcher.join()
    samples.append(cgroup_sample())
    after = metrics(store)
    changes = {key: after[key] - objects[key] for key in after}
    health = run_command(program, env, ("doctor",))
    good = sum(row.get("exit") == 0 for row in rows)
    expected = (
        range(1, writers + 1)
        if workload == "prefix"
        else {
            "scan": (writers,),
            "check": (0,),
            "doctor": (writers,),
            "release": (writers,),
            "disjoint": (writers,),
            "family": (writers,),
            "overlap": (1,),
            "semaphore": (1,),
        }[workload]
    )
    rejected = []
    if good not in expected or any(row.get("exit") not in (0, 1) for row in rows) or health["exit"] != 0:
        rejected.append("operation or store invariant failed")
    if workload == "check" and any((row.get("first_event") or {}).get("state") != "held" for row in rows):
        rejected.append("check did not observe the seeded reservation")
    # Set before running. Keep cells that cross either guard, marked rejected.
    if max(row["pids"] for row in samples) >= 230:
        rejected.append("process count reached the benchmark threshold of 230")
    if max(row["memory_bytes"] for row in samples) >= int(2 * 1024**3 * 0.85):
        rejected.append("cgroup memory reached 85% of the guard")
    pressure_keys = ("max", "oom", "oom_kill")
    if any(int(samples[-1]["memory_events"][key]) > int(samples[0]["memory_events"][key]) for key in pressure_keys):
        rejected.append("cgroup limit events increased")
    if cache_result and not cache_result["verified"]:
        rejected.append("loose-object residency did not match the requested condition")
    return {
        "cache": cache_result,
        "workload": workload,
        "size": size,
        "writers": writers,
        "operations": rows,
        "cgroup": samples,
        "object_delta": changes,
        "store_healthy": health["exit"] == 0,
        "rejected": rejected,
    }


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bucket", choices=("small", "large"), required=True)
    parser.add_argument("--phase", choices=("timing", "ref-attempts"), required=True)
    parser.add_argument("--repeat", type=int, choices=(1, 2, 3), default=2)
    parser.add_argument("--writers", type=int, choices=(1, 4, 16), nargs="+", default=[1, 4, 16])
    parser.add_argument("--workloads", choices=AVAILABLE_CASES, nargs="+", default=list(CASE_TYPES))
    parser.add_argument("--executable", help="alternate executable staged in the guarded checkout")
    parser.add_argument("--executable-sha256", help="expected SHA-256 from the verified artifact inventory")
    parser.add_argument("--start-cell", type=int, default=0, help="first zero-based shuffled cell")
    parser.add_argument("--cell-count", type=int, help="number of consecutive shuffled cells to run")
    args = parser.parse_args()
    if (args.executable is None) != (args.executable_sha256 is None):
        parser.error("--executable and --executable-sha256 must be supplied together")
    if len(args.workloads) != len(set(args.workloads)):
        parser.error("--workloads must name each selected workload once")
    total = len(cells(args))
    stop = total if args.cell_count is None else args.start_cell + args.cell_count
    if not 0 <= args.start_cell < stop <= total:
        parser.error(f"cell range must be nonempty and within the {total}-cell shuffled schedule")
    return args


def condition(name, store):
    leaves = [path for path in (store / "objects").glob("*/*") if path.is_file()]
    for path in leaves:
        resident(path, name)
    checked = [resident(path) for path in leaves]
    resident_pages = sum(item[0] for item in checked)
    total_pages = sum(item[1] for item in checked)
    return {
        "condition": name,
        "loose_pages": total_pages,
        "resident_pages": resident_pages,
        "verified": resident_pages == (total_pages if name == "warm" else 0),
    }


def fixture(base, size, history, program):
    store = base / f"template-{size}-{history}.git"
    store_git(store, "init", "--quiet", "--bare")
    with tempfile.TemporaryDirectory(prefix="seed-", dir=base) as scratch:
        for generation in range(5 if history == "churned" else 1):
            bulk_root(store, Path(scratch) / str(generation), size, generation)
    must(program, environment(store), "doctor")
    return store


def trace_environment(base):
    shim = base / "ref-attempt-shim"
    shim.mkdir()
    command = shim / "git"
    command.write_text("""#!/bin/sh
case " $* " in
    *" update-ref --no-deref --stdin "*) printf '%s\\n' attempt >> "$GIT_LOCKS_BENCH_REF_TRACE" ;;
esac
exec "$GIT_LOCKS_BENCH_REAL_GIT" "$@"
""")
    command.chmod(0o755)
    real = shutil.which("git")
    assert real

    def environment(env, index):
        return dict(
            env,
            PATH=f"{shim}{os.pathsep}{env['PATH']}",
            GIT_LOCKS_BENCH_REAL_GIT=real,
            GIT_LOCKS_BENCH_REF_TRACE=str(base / f"worker-{index}.refs"),
        )

    return environment


def cells(args):
    sizes = ((1, "fresh"), (32, "fresh")) if args.bucket == "small" else ((1024, "fresh"), (1024, "churned"))
    result = list(itertools.product(range(args.repeat), sizes, args.writers, ("warm", "cold"), args.workloads))
    random.Random(SEED).shuffle(result)
    return result


def checked_program(executable, expected):
    if executable is not None and expected is None:
        raise ValueError("alternate executable needs its expected SHA-256")
    path = Path(executable).resolve(strict=True) if executable is not None else PROGRAM
    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"benchmark executable is not a runnable file: {path}")
    with path.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    if expected is not None and digest != expected:
        raise ValueError("benchmark executable SHA-256 does not match the requested artifact")
    return path, digest


def main():
    args = arguments()
    if not Path("/.dockerenv").is_file() or ROOT != Path("/work"):
        raise SystemExit("Run this benchmark with the guarded devrun worker.")
    if {path.name for path in Path("/sys/class/net").iterdir()} != {"lo"}:
        raise SystemExit("The benchmark requires an offline worker.")
    source = os.environ.get("DEVRUN_HEAD", "")
    if len(source) != 40 or any(ch not in "0123456789abcdef" for ch in source):
        raise SystemExit("Run devrun with --commit to pin the benchmark source.")
    limits = {name: Path(f"/sys/fs/cgroup/{name}").read_text().strip() for name in ("memory.max", "memory.swap.max", "pids.max", "cpu.max")}
    quota, period = limits["cpu.max"].split()
    if quota == "max" or int(quota) != 2 * int(period) or limits["memory.max"] != str(2 * 1024**3) or limits["memory.swap.max"] != "0":
        raise SystemExit("The benchmark requires 2 CPUs, 2 GiB memory, and no container swap.")
    try:
        program, executable_digest = checked_program(args.executable, args.executable_sha256)
    except (ValueError, OSError) as error:
        raise SystemExit(str(error)) from error
    schedule = cells(args)
    stop = None if args.cell_count is None else args.start_cell + args.cell_count
    selected = schedule[args.start_cell : stop]
    output = Path("/scratch/out") / f"{args.bucket}-{args.phase}"
    output.mkdir()
    metadata = {
        "source": source,
        "executable_sha256": executable_digest,
        "git": git("--version").strip(),
        "seed": SEED,
        "settings": vars(args),
        "cells": selected,
        "first_cell_index": args.start_cell,
        "total_schedule_cells": len(schedule),
        "limits": limits,
        "rejection": {
            "min_free_bytes": 50 * 1024**3,
            "max_cgroup_processes": 229,
            "max_cgroup_memory_fraction": 0.85,
            "max_operation_seconds": 90,
        },
        "scope": "loose-object data residency; directory and inode caches are not controlled",
        "data_limit_bytes": 8 * 1024**2,
    }
    (output / "method.json").write_text(json.dumps(metadata, indent=2) + "\n")
    with tempfile.TemporaryDirectory(prefix="single-root-benchmark-", dir="/work") as temporary:
        base = Path(temporary)
        shapes = sorted({shape for _, shape, _, _, _ in selected})
        templates = {shape: fixture(base, *shape, program) for shape in shapes}
        with (output / "observations.jsonl").open("w") as evidence:
            for index, (repeat, (size, history), writers, cache, workload) in enumerate(selected, args.start_cell):
                free = shutil.disk_usage(base).free
                if free < metadata["rejection"]["min_free_bytes"] or evidence.tell() >= metadata["data_limit_bytes"]:
                    evidence.write(json.dumps({"index": index, "rejected": ["disk or retained data limit reached"]}) + "\n")
                    break
                with tempfile.TemporaryDirectory(prefix=f"cell-{index}-", dir=base) as scratch:
                    case = Path(scratch)
                    store = case / "store.git"
                    shutil.copytree(templates[(size, history)], store)
                    trace = trace_environment(case) if args.phase == "ref-attempts" else None
                    try:
                        result = outcome(
                            workload,
                            size,
                            store,
                            program,
                            writers,
                            cache_check=lambda directory, treatment=cache: condition(treatment, directory),
                            trace=trace,
                        )
                        if trace:
                            for row in result["operations"]:
                                log = case / f"worker-{row['worker']}.refs"
                                calls = log.read_text().count("\n") if log.exists() else 0
                                row["update_ref_attempts"] = calls
                                if workload in READ_CASES and calls:
                                    result["rejected"].append("read workload attempted a root publication")
                                if row.get("exit") == 0 and workload not in READ_CASES:
                                    if calls == 0:
                                        result["rejected"].append("publication tracer observed no successful write")
                                    else:
                                        row["publication_retries"] = calls - 1
                    except (AssertionError, OSError, ValueError, subprocess.SubprocessError) as error:
                        result = {"rejected": [f"capture failed: {error}"]}
                    result.update(
                        index=index,
                        repeat=repeat,
                        size=size,
                        history=history,
                        workload=workload,
                        writers=writers,
                        cache_requested=cache,
                        free_before_bytes=free,
                    )
                    evidence.write(json.dumps(result) + "\n")
                    evidence.flush()
                    print(
                        f"{index + 1}/{len(schedule)} {workload} {size} {history} {cache} {writers}: {result['rejected'] or 'accepted'}",
                        flush=True,
                    )


if __name__ == "__main__":
    main()
