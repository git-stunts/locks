"""Calibrate single-root benchmark fixture construction and larger read cells."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import importlib.util

FILE = Path(__file__).with_name("single-root.py")
SPEC = importlib.util.spec_from_file_location("pilot", FILE)
PILOT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PILOT)
OUTPUT = Path("/work/artifacts/single-root-bulk-calibration")
ROOT_REF = "refs/locks/state"
SIZES = (1, 32, 1024)


def git(store, *args, data=None):
    return subprocess.run(["git", f"--git-dir={store}", *args], input=data, text=True,
                          capture_output=True, check=True, timeout=30).stdout.strip()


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
    objects = git(store, "hash-object", "-w", "--stdin-paths", data="\n".join(record_paths) + "\n").splitlines()
    assert len(objects) == size and all(len(oid) == 40 for oid in objects)
    jobs = []
    paths = []
    for number, oid in enumerate(objects):
        path = plain_path(number).encode()
        path_oid = hashlib.sha1(f"blob {len(path)}\0".encode() + path, usedforsecurity=False).hexdigest()
        jobs.append(f"100644 blob {oid}\tseed-{number:04d}\n")
        paths.append(f"100644 blob {oid}\t{path_oid}\n")
    children = {
        "jobs": git(store, "mktree", data="".join(jobs)),
        "paths": git(store, "mktree", data="".join(paths)),
    }
    root = git(store, "mktree", data="".join(f"040000 tree {oid}\t{name}\n" for name, oid in children.items()))
    git(store, "update-ref", ROOT_REF, root)
    return root


def normalized_jobs(store):
    jobs = {}
    for line in git(store, "ls-tree", ROOT_REF + ":jobs").splitlines():
        fields, name = line.split("\t")
        oid = fields.split()[-1]
        record = git(store, "cat-file", "blob", oid)
        jobs[name] = tuple(row for row in record.splitlines() if not row.startswith("acquisition: "))
    return jobs


def calibrate(reference, store):
    git(reference, "init", "--quiet", "--bare")
    env = environment(reference)
    for number in range(3):
        PILOT.must(env, "claim", "--job", f"seed-{number:04d}", "--holder", "pilot", plain_path(number))
    assert normalized_jobs(store) == normalized_jobs(reference), "bulk records differ from real CLI claims"
    for tree in (store, reference):
        listing = PILOT.run(environment(tree), ("list", "--no-init"))
        assert listing["exit"] == 0 and len(listing["events"]) == 3, listing
        PILOT.must(environment(tree), "doctor")


def check_cell(store, inputs, size, kind):
    git(store, "init", "--quiet", "--bare")
    generations = 5 if kind == "churned" else 1
    for generation in range(generations):
        bulk_root(store, inputs / str(generation), size, generation)
    root = git(store, "rev-parse", ROOT_REF)
    doctor = PILOT.run(environment(store), ("doctor",))
    assert doctor["exit"] == 0 and doctor["events"][0]["healthy"], doctor
    names = git(store, "ls-tree", "--name-only", ROOT_REF + ":jobs").splitlines()
    assert len(names) == size
    first = PILOT.run(environment(store), ("check", plain_path(0)))
    second = PILOT.run(environment(store), ("check", "clear.md"))
    assert [row["events"][0]["state"] for row in (first, second)] == ["held", "free"]
    assert git(store, "rev-parse", ROOT_REF) == root
    return {"seed_jobs": size, "history": kind, "generations": generations, "root": root,
            "objects": PILOT.metrics(store), "first_check": first, "second_check": second,
            "doctor_elapsed_ns": doctor["elapsed_ns"]}


def main():
    subprocess.run(["node", str(PILOT.ROOT / "scripts/require-docker.mjs")], check=True)
    OUTPUT.mkdir()
    with tempfile.TemporaryDirectory(prefix="locks-bulk-calibration-") as work:
        base = Path(work)
        synthetic = base / "synthetic.git"
        git(synthetic, "init", "--quiet", "--bare")
        bulk_root(synthetic, base / "calibration-inputs", 3, 0)
        calibrate(base / "reference.git", synthetic)
        shutil.rmtree(base / "calibration-inputs")
        with (OUTPUT / "cells.jsonl").open("w") as rows:
            for size, kind in [*((size, "fresh") for size in SIZES), (SIZES[-1], "churned")]:
                case = f"{size}-{kind}"
                inputs = base / case
                inputs.mkdir()
                sample = check_cell(base / f"{case}.git", inputs, size, kind)
                rows.write(json.dumps(sample) + "\n")
                rows.flush()
                print(f"Validated {size} jobs ({kind})", flush=True)
    (OUTPUT / "source.json").write_text(json.dumps({"source": PILOT.REVISION,
        "sha256": hashlib.sha256(PILOT.PROGRAM.read_bytes()).hexdigest()}, indent=2) + "\n")


if __name__ == "__main__":
    main()
