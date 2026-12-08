"""Check the benchmark's 16-writer configuration against the guarded limits."""
import concurrent.futures
import importlib.util
import json
import os
from pathlib import Path
import random
import shutil
import signal
import subprocess
import tempfile
import threading
import time

SPEC = importlib.util.spec_from_file_location("bulk", Path(__file__).with_name("bulk-calibration.py"))
BULK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BULK)
PILOT = BULK.PILOT
OUTPUT = Path("/work/artifacts/single-root-writer-calibration")
WRITERS = 16
SEED = 91329


def cgroup_sample():
    return {
        "at_ns": time.monotonic_ns(),
        "memory_bytes": int(Path("/sys/fs/cgroup/memory.current").read_text()),
        "memory_events": dict(line.split() for line in Path("/sys/fs/cgroup/memory.events").read_text().splitlines()),
        "pids": int(Path("/sys/fs/cgroup/pids.current").read_text()),
        "cpu": dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines()),
    }


def outcome(workload, size, store, writers=WRITERS, cache_check=None, trace=None):
    env = BULK.environment(store)
    if workload == "family":
        PILOT.must(env, "claim", "--job", "parent", "--holder", "pilot", "parent-control.md")
    if workload == "semaphore":
        PILOT.must(env, "sem", "create", "gpu", "--capacity", "1")
    objects = PILOT.metrics(store)
    barrier = threading.Barrier(writers)
    done = threading.Event()
    cache_result = cache_check(store) if cache_check else None
    samples = [cgroup_sample()]

    def sample():
        while not done.wait(0.125):
            samples.append(cgroup_sample())

    def run(index):
        args = PILOT.command(workload, index)
        barrier.wait(timeout=10)
        trial_env = trace(env, index) if trace else env
        start = time.perf_counter_ns()
        with subprocess.Popen([PILOT.PROGRAM, *args], env=trial_env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True) as proc:
            try:
                stdout, stderr = proc.communicate(timeout=90)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.communicate()
                return {"worker": index, "elapsed_ns": time.perf_counter_ns() - start,
                        "error": "operation exceeded 90 seconds"}
        elapsed = time.perf_counter_ns() - start
        text = (stdout + stderr).splitlines()
        lines = [json.loads(line) for line in text]
        return {"worker": index, "elapsed_ns": elapsed, "exit": proc.returncode, "event_count": len(lines),
                "first_event": lines[0] if lines else None}

    watcher = threading.Thread(target=sample)
    watcher.start()
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=writers) as pool:
            rows = list(pool.map(run, range(writers)))
    finally:
        done.set()
        watcher.join()
    samples.append(cgroup_sample())
    after = PILOT.metrics(store)
    changes = {key: after[key] - objects[key] for key in after}
    health = PILOT.run(env, ("doctor",))
    good = sum(row.get("exit") == 0 for row in rows)
    expected = range(1, writers + 1) if workload == "prefix" else {
        "scan": (writers,), "disjoint": (writers,), "family": (writers,), "overlap": (1,), "semaphore": (1,),
    }[workload]
    rejected = []
    if good not in expected or any(row.get("exit") not in (0, 1) for row in rows) or health["exit"] != 0:
        rejected.append("operation or store invariant failed")
    # Set before running. Keep cells that cross either guard, marked rejected.
    if max(row["pids"] for row in samples) >= 230:
        rejected.append("process count reached 230 of 256")
    if max(row["memory_bytes"] for row in samples) >= int(2 * 1024**3 * 0.85):
        rejected.append("cgroup memory reached 85% of the guard")
    pressure_keys = ("max", "oom", "oom_kill")
    if any(int(samples[-1]["memory_events"][key]) > int(samples[0]["memory_events"][key]) for key in pressure_keys):
        rejected.append("cgroup limit events increased")
    if cache_result and not cache_result["verified"]:
        rejected.append("loose-object residency did not match the requested condition")
    return {"cache": cache_result, "workload": workload, "size": size, "writers": writers, "operations": rows,
            "cgroup": samples, "object_delta": changes, "store_healthy": health["exit"] == 0,
            "rejected": rejected}


def main():
    subprocess.run(["node", str(PILOT.ROOT / "scripts/require-docker.mjs")], check=True)
    OUTPUT.mkdir()
    cells = [(w, n) for w in PILOT.CASE_TYPES for n in (32, 1024)]
    random.Random(SEED).shuffle(cells)
    (OUTPUT / "method.json").write_text(json.dumps({"source": PILOT.REVISION, "seed": SEED,
        "cells": cells, "trace": False, "cache_condition": "fresh copied store; OS cache unverified"}, indent=2) + "\n")
    with tempfile.TemporaryDirectory(prefix="locks-writer-pilot-") as work:
        base = Path(work)
        for size in (32, 1024):
            template = base / f"template-{size}.git"
            BULK.git(template, "init", "--quiet", "--bare")
            BULK.bulk_root(template, base / f"inputs-{size}", size, 0)
            PILOT.must(BULK.environment(template), "doctor")
        with (OUTPUT / "cells.jsonl").open("w") as evidence:
            for workload, size in cells:
                target = base / f"{workload}-{size}.git"
                shutil.copytree(base / f"template-{size}.git", target)
                try:
                    row = outcome(workload, size, target)
                    evidence.write(json.dumps(row) + "\n")
                    evidence.flush()
                    print(f"{workload}, {size} jobs: {row['rejected'] or 'passed'}", flush=True)
                finally:
                    shutil.rmtree(target)


if __name__ == "__main__":
    main()
