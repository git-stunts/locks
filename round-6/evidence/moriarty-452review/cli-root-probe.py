"""Compare CLI --root resolution with direct verify() for a receipt under /work/artifacts."""
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

with tempfile.TemporaryDirectory(dir="/work/artifacts") as temp:
    output = Path(temp) / "run"
    output.mkdir()
    (output / "matrix.json").write_bytes(b"first matrix")
    (output / "receipt.json").write_text(json.dumps({
        "matrix.json": hashlib.sha256(b"first matrix").hexdigest()
    }))
    cli = subprocess.run(
        ["python3", "test/observation/verify-evidence.py", "--root", str(output),
         "--pair", "receipt.json", "."],
        text=True, capture_output=True, check=False,
    )
    print(json.dumps({
        "root": str(output),
        "cli_returncode": cli.returncode,
        "cli_stdout": cli.stdout,
        "cli_stderr": cli.stderr,
    }, indent=2))
