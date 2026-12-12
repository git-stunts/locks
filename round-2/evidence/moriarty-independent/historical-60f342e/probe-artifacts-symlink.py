#!/usr/bin/env python3
"""Compare receipt verification through /work/artifacts and through its resolved path."""
import hashlib
import json
import os
import runpy
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
verify = runpy.run_path(str(ROOT / "test/observation/verify-evidence.py"))["verify"]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def write_receipt(directory):
    files = {
        "source/bin/git-locks": b"#!/usr/bin/env bash\n",
        "scripts/run.sh": b"echo run\n",
        "artifacts/result.json": b'{"ok": true}\n',
    }
    for relative, data in files.items():
        path = directory / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    receipt = {
        "schema": "git-locks-evidence-receipt/1",
        "implementation": "bash-reference",
        "source": {"revision": "a" * 40, "files": {"source/bin/git-locks": sha256(files["source/bin/git-locks"])}},
        "scripts": {"scripts/run.sh": sha256(files["scripts/run.sh"])},
        "tools": {"git": {"version": "2.39.0"}},
        "fixture_seed": 7,
        "command": ["bash", "scripts/run.sh"],
        "environment": {"LC_ALL": "C"},
        "artifacts": {"artifacts/result.json": sha256(files["artifacts/result.json"])},
    }
    (directory / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")


def main():
    artifacts = Path("/work/artifacts")
    result = {
        "artifacts_is_symlink": artifacts.is_symlink(),
        "artifacts_target": os.readlink(artifacts) if artifacts.is_symlink() else None,
        "artifacts_resolved": str(artifacts.resolve()),
    }
    with tempfile.TemporaryDirectory(dir="/work/artifacts") as temp:
        unresolved = Path(temp) / "run"
        unresolved.mkdir()
        write_receipt(unresolved)
        resolved = unresolved.resolve()
        result["unresolved_path"] = str(unresolved)
        result["resolved_path"] = str(resolved)
        result["unresolved"] = list(verify(unresolved, "receipt.json", "."))
        result["resolved"] = list(verify(resolved, "receipt.json", "."))
    json.dump(result, sys.stdout, indent=2)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
