#!/usr/bin/env python3
"""Verify every retained-evidence directory against its manifest, reading the copied working tree.

Each target is a directory, or a single file, paired with a manifest. A manifest is either a flat JSON object
mapping paths relative to the target's directory to SHA-1 (40 hex) or SHA-256 (64 hex) digests, or an evidence
receipt (schema/evidence-receipt.schema.json) whose source archive or files, scripts and artifacts are such maps. A target
fails when a listed file is missing, is not a regular file or has other bytes, when a directory holds a regular
file, symbolic link or other entry its manifest does not list (the manifest itself excepted), or when a listed
path is not a normalized relative path inside the target, or when a subdirectory is empty or cannot be listed. Nothing is read from Git: the files on disk, which
include staged and uncommitted changes, are the evidence. Exit 0 when every target verifies, 1 otherwise.
"""

import subprocess as _guard_subprocess
from pathlib import Path as _GuardPath

_guard_subprocess.run(["node", str(_GuardPath(__file__).resolve().parents[2] / "scripts/require-docker.mjs")], check=True)

import argparse
import json
import runpy
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
integrity = runpy.run_path(str(ROOT / "scripts/evidence_integrity.py"))
verify = integrity["verify"]
HISTORICAL_EVIDENCE = integrity["HISTORICAL_EVIDENCE"]
HISTORICAL_MANIFEST = integrity["HISTORICAL_MANIFEST"]
HISTORICAL_SOURCE = integrity["HISTORICAL_SOURCE"]
# (manifest, target), repository-relative. Every retained-evidence directory belongs here.
TARGETS = (
    ("docs/studies/membership-observation/evidence/sha256.json", "docs/studies/membership-observation/evidence"),
    ("docs/benchmarks/results/2026-09-22/sha256.json", "docs/benchmarks/results/2026-09-22"),
    ("docs/benchmarks/results/2026-12-07-single-root/sha256.json", "docs/benchmarks/results/2026-12-07-single-root"),
    (f"{HISTORICAL_EVIDENCE}/sha256.json", HISTORICAL_EVIDENCE),
    (HISTORICAL_MANIFEST, HISTORICAL_SOURCE),
    ("examples/cooperating-workers/recorded-run.sha256.json", "examples/cooperating-workers/recorded-run.json"),
)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT, help="tree holding the targets (default: this checkout)")
    parser.add_argument("--pair", nargs=2, action="append", metavar=("MANIFEST", "TARGET"),
                        help="verify TARGET against MANIFEST, both relative to --root (default: every retained target)")
    parser.add_argument("--json", action="store_true", help="print one JSON report instead of the Verified lines")
    args = parser.parse_args()
    reports = []
    for manifest, target in args.pair or TARGETS:
        count, failures = verify(args.root.resolve(), manifest, target)
        # Integrity is all a hash check shows; it says nothing about coverage or review.
        reports.append({"target": target, "manifest": manifest, "integrity": "fail" if failures else "pass",
                        "paths": count, "coverage": "not evaluated", "review": "not evaluated", "failures": failures})
        for failure in failures:
            print(failure, file=sys.stderr)
        if not failures and not args.json:
            print(f"Verified {count} paths in {target}")
    if args.json:
        print(json.dumps(reports))
    return 1 if any(report["failures"] for report in reports) else 0


if __name__ == "__main__":
    sys.exit(main())
