"""Small calibration for the single-root Bash benchmark."""
import concurrent.futures
import hashlib
import itertools
import json
import os
from pathlib import Path
import random
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
PROGRAM = ROOT / "bin/git-locks"
SEED = 9173
CASE_TYPES = ("scan", "disjoint", "overlap", "prefix", "family", "semaphore")
OUTPUT = Path("/work/artifacts/single-root-pilot-02")
REVISION = "e0ef589f72d08cf9bcbbbab8373abdd0712a7bfc"


def git(*args):
    return subprocess.run(["git", *args], text=True, capture_output=True, check=True).stdout


def metrics(store):
    objects = [path for path in (store / "objects").glob("*/*") if path.is_file()]
    return {"objects": len(objects), "object_bytes": sum(path.stat().st_size for path in objects)}


def host_sample():
    return {
        "at_ns": time.monotonic_ns(),
        "load": os.getloadavg(),
        "memory": dict(line.split(":", 1) for line in Path("/proc/meminfo").read_text().splitlines()
                       if line.startswith(("MemAvailable:", "SwapTotal:", "SwapFree:"))),
        "cgroup_memory": Path("/sys/fs/cgroup/memory.current").read_text().strip(),
    }


def run(env, args):
    started = time.perf_counter_ns()
    result = subprocess.run([PROGRAM, *args], env=env, text=True, capture_output=True, check=False, timeout=20)
    elapsed = time.perf_counter_ns() - started
    events = [json.loads(line) for line in (result.stdout + result.stderr).splitlines()]
    return {"args": list(args), "elapsed_ns": elapsed, "exit": result.returncode, "events": events}


def must(env, *args):
    row = run(env, args)
    assert row["exit"] == 0, row


def command(workload, worker):
    job = f"sample-{worker}"
    if workload == "scan":
        return ("list", "--no-init")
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


def trial(index, workload, size, writers, parent):
    with tempfile.TemporaryDirectory(prefix="single-root-", dir=parent) as directory:
        work = Path(directory)
        store = work / "store.git"
        git("init", "--quiet", "--bare", str(store))
        env = dict(os.environ, GIT_LOCKS_STORE=str(store), GIT_LOCKS_TEST_HOOKS="1", GIT_LOCKS_NOW="1000000")
        for item in range(size):
            must(env, "claim", "--job", f"seed-{item}", "--holder", "pilot", f"seed/item-{item}")
        if workload == "family":
            must(env, "claim", "--job", "parent", "--holder", "pilot", "parent-control.md")
        if workload == "semaphore":
            must(env, "sem", "create", "gpu", "--capacity", "1")
        before = metrics(store)
        telemetry = [host_sample()]
        done = threading.Event()
        barrier = threading.Barrier(writers)

        def sample():
            while not done.wait(0.025):
                telemetry.append(host_sample())

        def measure(worker):
            trace = work / f"trace-{worker}"
            barrier.wait(timeout=10)
            row = run(dict(env, GIT_LOCKS_TRACE=str(trace)), command(workload, worker))
            lines = trace.read_text().splitlines() if trace.exists() else []
            row.update(worker=worker, snapshots=sum(line.startswith("snapshot ") for line in lines),
                       parsed_records=sum(line.startswith("parse ") for line in lines))
            return row

        sampler = threading.Thread(target=sample)
        sampler.start()
        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=writers) as pool:
                rows = list(pool.map(measure, range(writers)))
        finally:
            done.set()
            sampler.join()
        telemetry.append(host_sample())
        after = metrics(store)
        successes = sum(row["exit"] == 0 for row in rows)
        admissible = range(1, writers + 1) if workload == "prefix" else {
            "scan": (writers,), "disjoint": (writers,), "family": (writers,),
            "semaphore": (1,), "overlap": (1,),
        }[workload]
        assert successes in admissible and all(row["exit"] in (0, 1) for row in rows), rows
        must(env, "doctor")
        return {"index": index, "workload": workload, "seed_jobs": size, "writers": writers,
                "operations": rows, "object_delta": {key: after[key] - before[key] for key in before},
                "telemetry": telemetry}


def main():
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    OUTPUT.mkdir()
    cells = list(itertools.product(CASE_TYPES, (1, 12), (1, 4)))
    random.Random(SEED).shuffle(cells)
    metadata = {"source": REVISION, "executable_sha256": hashlib.sha256(PROGRAM.read_bytes()).hexdigest(),
                "seed": SEED, "git": git("--version").strip(), "cells": len(cells),
                "trace": "enabled; pilot timings include trace I/O"}
    (OUTPUT / "metadata.json").write_text(json.dumps(metadata, indent=2) + "\n")
    with tempfile.TemporaryDirectory(prefix="locks-pilot-") as work:
        with (OUTPUT / "observations.jsonl").open("w") as observations:
            for index, cell in enumerate(cells):
                try:
                    sample = trial(index, *cell, work)
                    observations.write(json.dumps(sample) + "\n")
                except Exception as error:
                    observations.write(json.dumps({"index": index, "cell": cell, "error": str(error)}) + "\n")
                    observations.flush()
                    raise
                observations.flush()
    print(f"{len(cells)} guarded pilot cells passed")


if __name__ == "__main__":
    main()
