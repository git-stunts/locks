"""Assemble deterministic Git Locks release assets for a checked source revision."""

import argparse
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def prepare(source: str, output: Path) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", source):
        raise ValueError("source must be a full Git object ID")

    program = (ROOT / "bin/git-locks").read_bytes()
    versions = re.findall(rb"^VERSION='([^'\n]+)'$", program, re.MULTILINE)
    if len(versions) != 1 or not program.endswith(b"\n"):
        raise ValueError("built executable has no unique VERSION or final newline")
    version = versions[0].decode("ascii")

    manifest = {
        "format": "git-locks-release/1",
        "source_commit": source,
        "version": version,
        "bash_floor": "4.4",
        "build_command": "make build",
    }
    payloads = {
        "git-locks": program + f"# git-locks-release-source: {source}\n".encode(),
        "git-locks.schema.json": (ROOT / "schema/git-locks.schema.json").read_bytes(),
        "release-manifest.json": (json.dumps(manifest, indent=2) + "\n").encode(),
    }
    output.mkdir()
    for name, data in payloads.items():
        (output / name).write_bytes(data)
    (output / "git-locks").chmod(0o755)
    (output / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n"
        for name, data in payloads.items()
    ))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, help="full Git commit of the build")
    parser.add_argument("--output", type=Path, required=True, help="new artifact directory")
    args = parser.parse_args()
    try:
        prepare(args.source, args.output)
    except (OSError, ValueError) as error:
        parser.exit(1, f"release-artifacts: {error}\n")


if __name__ == "__main__":
    main()
