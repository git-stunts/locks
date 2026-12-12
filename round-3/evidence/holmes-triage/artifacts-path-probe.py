"""Probe descriptor reads through /work/artifacts and /evidence/artifacts."""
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
print("evidence_artifacts_is_dir", Path("/evidence/artifacts").is_dir())


def fixture(directory):
    output = Path(directory) / "run"
    output.mkdir()
    payload = b"plain fixture\n"
    (output / "schema").write_bytes(payload)
    (output / "receipt.json").write_text(json.dumps({"schema": hashlib.sha256(payload).hexdigest()}))
    return output


with tempfile.TemporaryDirectory(dir="/work/artifacts") as temp:
    output = fixture(temp)
    print("symlink_output", output)
    print("symlink_output_resolve", output.resolve())
    try:
        data = read_regular(output / "receipt.json")
        print("symlink_direct_read_regular", "ok", len(data))
    except Exception as error:
        print("symlink_direct_read_regular", type(error).__name__, error)
    print("symlink_direct_verify", verify(output, "receipt.json", "."))
    print("symlink_resolved_verify", verify(output.resolve(), "receipt.json", "."))
    cli = subprocess.run(
        [sys.executable, "test/observation/verify-evidence.py", "--root", str(output), "--pair", "receipt.json", "."],
        text=True,
        capture_output=True,
        check=False,
    )
    print("symlink_cli_exit", cli.returncode)
    print("symlink_cli_stdout", cli.stdout.strip())
    print("symlink_cli_stderr", cli.stderr.strip())

with tempfile.TemporaryDirectory(dir="/evidence/artifacts") as temp:
    output = fixture(temp)
    print("real_output", output)
    print("real_output_is_symlink_parent", Path("/evidence/artifacts").is_symlink())
    try:
        data = read_regular(output / "receipt.json")
        print("real_direct_read_regular", "ok", len(data))
    except Exception as error:
        print("real_direct_read_regular", type(error).__name__, error)
    print("real_direct_verify", verify(output, "receipt.json", "."))
    alias = Path(temp) / "alias-dir"
    alias.symlink_to(output, target_is_directory=True)
    print("real_alias_verify", verify(alias, "receipt.json", "."))
