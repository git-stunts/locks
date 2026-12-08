"""Check a built Rust preview against the release command set and retain its identity."""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def check_commands(binary: Path) -> None:
    reference = (ROOT / "bin/git-locks").read_text()
    commands = dict.fromkeys(re.findall(r"^#   git locks ([a-z][a-z-]*)\b", reference, re.MULTILINE))
    if not commands:
        raise ValueError("the Bash reference lists no commands")
    for command in commands:
        result = subprocess.run([str(binary), command, "--help"], capture_output=True, check=False, timeout=10)
        if result.returncode or result.stderr:
            raise ValueError(f"incomplete command set: {command}")
        try:
            response = json.loads(result.stdout)
        except (ValueError, UnicodeError) as error:
            raise ValueError(f"incomplete command set: {command}") from error
        if not isinstance(response, dict) or response.get("event") != "usage":
            raise ValueError(f"incomplete command set: {command}")
        usage = response.get("usage")
        if not isinstance(usage, str) or not usage.startswith("usage: git locks "):
            raise ValueError(f"incomplete command set: {command}")
        if command != "help" and usage.split()[3:4] != [command]:
            raise ValueError(f"incomplete command set: {command}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True)
    parser.add_argument("--source", required=True)
    parser.add_argument("--rustc-version", required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        schema = json.loads((ROOT / "schema/release-manifest.schema.json").read_text())
        properties = schema["properties"]["rust_candidates"]["items"]["properties"]
        if args.target not in properties["target"]["enum"]:
            raise ValueError(f"unsupported Rust candidate platform: {args.target}")
        if not re.fullmatch(properties["source_commit"]["pattern"], args.source):
            raise ValueError("source must be a full Git object ID")
        if not re.fullmatch(properties["rustc_version"]["pattern"], args.rustc_version):
            raise ValueError("rustc-version must contain one rustc version line")
        binary = args.binary.resolve(strict=True)
        check_commands(binary)
        entry = {
            "filename": f"git-locks-preview-{args.target}",
            "target": args.target,
            "rustc_version": args.rustc_version,
            "cargo_lock_sha256": hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest(),
            "source_commit": args.source,
            "build_command": f"cargo build --release --locked --bin git-locks-preview --target {args.target}",
        }
        args.output.mkdir()
        destination = args.output / "git-locks-preview"
        shutil.copyfile(binary, destination)
        destination.chmod(0o755)
        (args.output / "candidate.json").write_text(json.dumps(entry, indent=2) + "\n")
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"stage-rust-candidate: {error}\n")


if __name__ == "__main__":
    main()
