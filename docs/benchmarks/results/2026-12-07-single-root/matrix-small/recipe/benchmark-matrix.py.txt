"""Seeded matrix, verified loose-object cache conditions, raw per-operation evidence."""
import argparse
import hashlib
import importlib.util
import itertools
import json
import os
from pathlib import Path
import random
import shutil
import tempfile


def import_local(name):
    path = Path(__file__).with_name(name + ".py")
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CACHE = import_local("store-cache-calibration")
WRITER = import_local("writer-calibration")
BULK = CACHE.BULK
PILOT = BULK.PILOT
SEED = 912026


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bucket", choices=("small", "large"), required=True)
    parser.add_argument("--phase", choices=("timing", "ref-attempts"), required=True)
    parser.add_argument("--repeat", type=int, choices=(1, 2, 3), default=2)
    parser.add_argument("--writers", type=int, choices=(1, 4, 16), nargs="+", default=[1, 4, 16])
    return parser.parse_args()


def condition(name, store):
    leaves = [path for path in (store / "objects").glob("*/*") if path.is_file()]
    for path in leaves:
        CACHE.resident(path, name)
    checked = [CACHE.resident(path) for path in leaves]
    resident_pages = sum(item[0] for item in checked)
    total_pages = sum(item[1] for item in checked)
    return {"condition": name, "loose_pages": total_pages, "resident_pages": resident_pages,
            "verified": resident_pages == (total_pages if name == "warm" else 0)}


def fixture(base, size, history):
    store = base / f"template-{size}-{history}.git"
    BULK.git(store, "init", "--quiet", "--bare")
    with tempfile.TemporaryDirectory(prefix="seed-", dir=base) as scratch:
        for generation in range(5 if history == "churned" else 1):
            BULK.bulk_root(store, Path(scratch) / str(generation), size, generation)
    PILOT.must(BULK.environment(store), "doctor")
    return store


def trace_environment(base):
    shim = base / "ref-attempt-shim"
    shim.mkdir()
    command = shim / "git"
    command.write_text('''#!/bin/sh
case " $* " in
    *" update-ref --no-deref --stdin "*) printf '%s\\n' attempt >> "$GIT_LOCKS_BENCH_REF_TRACE" ;;
esac
exec "$GIT_LOCKS_BENCH_REAL_GIT" "$@"
''')
    command.chmod(0o755)
    real = shutil.which("git")
    assert real

    def environment(env, index):
        return dict(env, PATH=f"{shim}{os.pathsep}{env['PATH']}", GIT_LOCKS_BENCH_REAL_GIT=real,
                    GIT_LOCKS_BENCH_REF_TRACE=str(base / f"worker-{index}.refs"))
    return environment


def cells(args):
    sizes = ((1, "fresh"), (32, "fresh")) if args.bucket == "small" else ((1024, "fresh"), (1024, "churned"))
    result = list(itertools.product(range(args.repeat), sizes, args.writers, ("warm", "cold"), PILOT.CASE_TYPES))
    random.Random(SEED).shuffle(result)
    return result


def main():
    args = arguments()
    selected = cells(args)
    output = Path("/scratch/out") / f"{args.bucket}-{args.phase}"
    output.mkdir()
    metadata = {
        "source": PILOT.REVISION,
        "executable_sha256": hashlib.sha256(PILOT.PROGRAM.read_bytes()).hexdigest(),
        "git": PILOT.git("--version").strip(),
        "seed": SEED,
        "settings": vars(args),
        "cells": selected,
        "limits": {name: Path(f"/sys/fs/cgroup/{name}").read_text().strip()
                   for name in ("memory.max", "memory.swap.max", "pids.max", "cpu.max")},
        "rejection": {"min_free_bytes": 50 * 1024**3, "max_cgroup_processes": 229,
                      "max_cgroup_memory_fraction": 0.85, "max_operation_seconds": 90},
        "scope": "loose-object data residency; directory and inode caches are not controlled",
        "data_limit_bytes": 32 * 1024**2,
    }
    (output / "method.json").write_text(json.dumps(metadata, indent=2) + "\n")
    with tempfile.TemporaryDirectory(prefix="single-root-benchmark-", dir="/work") as temporary:
        base = Path(temporary)
        shapes = sorted({shape for _, shape, _, _, _ in selected})
        templates = {shape: fixture(base, *shape) for shape in shapes}
        with (output / "observations.jsonl").open("w") as evidence:
            for index, (repeat, (size, history), writers, cache, workload) in enumerate(selected):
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
                        result = WRITER.outcome(workload, size, store, writers,
                                                cache_check=lambda directory: condition(cache, directory), trace=trace)
                        if trace:
                            for row in result["operations"]:
                                log = case / f"worker-{row['worker']}.refs"
                                calls = log.read_text().count("\n") if log.exists() else 0
                                row["update_ref_attempts"] = calls
                                if row.get("exit") == 0 and workload != "scan":
                                    if calls == 0:
                                        result["rejected"].append("publication tracer observed no successful write")
                                    else:
                                        row["publication_retries"] = calls - 1
                    except Exception as error:
                        result = {"rejected": [f"capture failed: {error}"]}
                    result.update(index=index, repeat=repeat, size=size, history=history, workload=workload,
                                  writers=writers, cache_requested=cache, free_before_bytes=free)
                    evidence.write(json.dumps(result) + "\n")
                    evidence.flush()
                    print(f"{index + 1}/{len(selected)} {workload} {size} {history} {cache} {writers}: "
                          f"{result['rejected'] or 'accepted'}", flush=True)


if __name__ == "__main__":
    main()
