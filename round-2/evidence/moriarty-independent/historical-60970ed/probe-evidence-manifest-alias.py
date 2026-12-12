#!/usr/bin/env python3
import hashlib, json, subprocess, sys, tempfile
from pathlib import Path
ROOT = Path(__file__).resolve().parent
VERIFIER = ROOT / "test/observation/verify-evidence.py"
with tempfile.TemporaryDirectory() as tmp:
    tree = Path(tmp)
    target = tree / "data"
    target.mkdir()
    payload = b"plain fixture\n"
    (target / "schema").write_bytes(payload)
    (tree / "sha256.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))
    (tree / "alias.json").symlink_to("sha256.json")
    result = subprocess.run(
        ["python3", str(VERIFIER), "--pair", "alias.json", "data", "--root", str(tree)],
        cwd=tree, text=True, capture_output=True, check=False,
    )
    json.dump({"returncode": result.returncode, "stdout": result.stdout, "stderr": result.stderr}, sys.stdout, indent=2)
    sys.stdout.write("\n")
