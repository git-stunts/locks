"""Inspect path components used by receipt verification under /work/artifacts."""
import json
import os
import runpy
import tempfile
from pathlib import Path

verify = runpy.run_path("scripts/evidence_integrity.py")["verify"]

def describe(path):
    path = Path(path)
    rows = []
    current = Path(path.anchor or ".")
    rows.append({
        "path": str(current),
        "exists": current.exists(),
        "is_symlink": current.is_symlink(),
        "is_dir": current.is_dir(),
    })
    for part in path.parts[1:]:
        current = current / part
        rows.append({
            "path": str(current),
            "exists": current.exists() or current.is_symlink(),
            "is_symlink": current.is_symlink(),
            "is_dir": current.is_dir(),
            "realpath": os.path.realpath(current) if current.exists() or current.is_symlink() else None,
        })
    return rows

report = {
    "cwd": os.getcwd(),
    "work": describe("/work"),
    "work_artifacts": describe("/work/artifacts"),
    "tmp": describe("/tmp"),
    "source": describe("/work/source"),
}

with tempfile.TemporaryDirectory(dir="/work/artifacts") as temp:
    output = Path(temp) / "run"
    output.mkdir()
    (output / "matrix.json").write_bytes(b"first matrix")
    (output / "receipt.json").write_text(json.dumps({
        "matrix.json": __import__("hashlib").sha256(b"first matrix").hexdigest()
    }))
    report["artifacts_temp"] = str(output)
    report["artifacts_temp_components"] = describe(output / "receipt.json")
    report["artifacts_verify"] = verify(output, "receipt.json", ".")
    report["artifacts_verify_resolved"] = verify(output.resolve(), "receipt.json", ".")

with tempfile.TemporaryDirectory() as temp:
    output = Path(temp) / "run"
    output.mkdir()
    (output / "matrix.json").write_bytes(b"first matrix")
    (output / "receipt.json").write_text(json.dumps({
        "matrix.json": __import__("hashlib").sha256(b"first matrix").hexdigest()
    }))
    report["tmp_temp"] = str(output)
    report["tmp_temp_components"] = describe(output / "receipt.json")
    report["tmp_verify"] = verify(output, "receipt.json", ".")
    report["tmp_verify_resolved"] = verify(output.resolve(), "receipt.json", ".")

print(json.dumps(report, indent=2, default=str))
