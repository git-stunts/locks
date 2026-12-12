#!/usr/bin/env python3
"""Probe parent-symlink and FIFO handling of the retained-evidence verifier."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
VERIFIER = ROOT / "test/observation/verify-evidence.py"


def run_verify(tree, manifest, target):
    return subprocess.run(
        ["python3", str(VERIFIER), "--pair", manifest, target, "--root", str(tree)],
        cwd=tree,
        text=True,
        capture_output=True,
        check=False,
    )


def main():
    results = {}
    with tempfile.TemporaryDirectory(prefix="probe-evidence-") as tmp:
        tree = Path(tmp)
        target = tree / "data"
        target.mkdir()
        payload = b"plain fixture\n"
        (target / "schema").write_bytes(payload)
        (tree / "sha256.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))

        alias = tree / "alias-dir"
        alias.symlink_to("data", target_is_directory=True)
        alias_file = run_verify(tree, "sha256.json", "alias-dir/schema")
        results["parent_symlink_file_target"] = {
            "returncode": alias_file.returncode,
            "stdout": alias_file.stdout,
            "stderr": alias_file.stderr,
        }
        alias_manifest = run_verify(tree, "alias-dir/schema", "data")
        results["parent_symlink_manifest"] = {
            "returncode": alias_manifest.returncode,
            "stdout": alias_manifest.stdout,
            "stderr": alias_manifest.stderr,
        }

        fifo_tree = tree / "fifo-case"
        fifo_tree.mkdir()
        fifo_data = fifo_tree / "data"
        fifo_data.mkdir()
        os.mkfifo(fifo_data / "schema")
        (fifo_tree / "sha256.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))
        fifo = run_verify(fifo_tree, "sha256.json", "data")
        results["listed_fifo"] = {
            "returncode": fifo.returncode,
            "stdout": fifo.stdout,
            "stderr": fifo.stderr,
        }

        link_tree = tree / "link-case"
        link_tree.mkdir()
        link_data = link_tree / "data"
        link_data.mkdir()
        (link_data / "real").write_bytes(payload)
        (link_data / "schema").symlink_to("real")
        (link_tree / "sha256.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))
        linked = run_verify(link_tree, "sha256.json", "data")
        results["listed_symlink"] = {
            "returncode": linked.returncode,
            "stdout": linked.stdout,
            "stderr": linked.stderr,
        }

    json.dump(results, sys.stdout, indent=2)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
