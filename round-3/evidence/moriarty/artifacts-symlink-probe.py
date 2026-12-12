"""Probe descriptor reads through the worker /work/artifacts symlink."""
import hashlib
import json
import os
import runpy
import subprocess
import sys
import tempfile
from pathlib import Path

verify = runpy.run_path("scripts/evidence_integrity.py")["verify"]
read_regular = runpy.run_path("scripts/evidence_integrity.py")["read_regular"]

print("artifacts_is_symlink", Path("/work/artifacts").is_symlink())
print("artifacts_target", os.readlink("/work/artifacts") if Path("/work/artifacts").is_symlink() else "N/A")
print("artifacts_resolve", str(Path("/work/artifacts").resolve()))
print("evidence_artifacts_is_symlink", Path("/evidence/artifacts").is_symlink())
print("evidence_artifacts_exists", Path("/evidence/artifacts").is_dir())

def write_receipt(output):
    output.mkdir()
    payload = b"plain fixture\n"
    (output / "schema").write_bytes(payload)
    (output / "receipt.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))

with tempfile.TemporaryDirectory(dir="/work/artifacts") as temp:
    output = Path(temp) / "run"
    write_receipt(output)
    print("output", output)
    print("output_resolve", output.resolve())
    try:
        data = read_regular(output / "receipt.json")
        print("direct_read_regular", "ok", len(data))
    except Exception as error:
        print("direct_read_regular", type(error).__name__, error)
    print("direct_verify", verify(output, "receipt.json", "."))
    print("resolved_verify", verify(output.resolve(), "receipt.json", "."))
    cli = subprocess.run(
        [sys.executable, "test/observation/verify-evidence.py", "--root", str(output), "--pair", "receipt.json", "."],
        text=True,
        capture_output=True,
        check=False,
    )
    print("cli_exit", cli.returncode)
    print("cli_stdout", cli.stdout.strip())
    print("cli_stderr", cli.stderr.strip())
    resolved_cli = subprocess.run(
        [sys.executable, "test/observation/verify-evidence.py", "--root", str(output.resolve()), "--pair", "receipt.json", "."],
        text=True,
        capture_output=True,
        check=False,
    )
    print("resolved_cli_exit", resolved_cli.returncode)
    print("resolved_cli_stdout", resolved_cli.stdout.strip())
    print("resolved_cli_stderr", resolved_cli.stderr.strip())

with tempfile.TemporaryDirectory(dir="/evidence/artifacts") as temp:
    output = Path(temp) / "run"
    write_receipt(output)
    print("evidence_output", output)
    print("evidence_direct_verify", verify(output, "receipt.json", "."))
    alias = output / "alias-dir"
    alias.symlink_to(output, target_is_directory=True)
    print("evidence_directory_alias", verify(output, "receipt.json", "alias-dir/schema"))
