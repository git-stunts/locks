"""Assemble deterministic Git Locks release assets for a checked source revision."""

import argparse
import hashlib
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST_TARGETS = ("x86_64-unknown-linux-gnu", "aarch64-apple-darwin")
RUST_FIELDS = {"filename", "target", "source_commit", "rustc_version", "cargo_lock_sha256", "build_command"}


def rust_candidates(source: str, directories: list[Path]) -> tuple[list[dict], dict[str, bytes]]:
    if not directories:
        return [], {}
    records = {}
    cargo_lock = hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest()
    for directory in directories:
        entry = json.loads((directory / "candidate.json").read_text())
        if not isinstance(entry, dict) or entry.keys() != RUST_FIELDS or not all(isinstance(value, str) for value in entry.values()):
            raise ValueError(f"invalid Rust candidate metadata in {directory}")
        target = entry["target"]
        if target not in RUST_TARGETS:
            raise ValueError(f"unsupported Rust candidate platform: {target}")
        name = f"git-locks-preview-{target}"
        if entry["filename"] != name:
            raise ValueError(f"unsupported Rust candidate filename: {entry['filename']} for {target}")
        if (target in records or entry["source_commit"] != source
                or entry["cargo_lock_sha256"] != cargo_lock or not re.fullmatch(r"rustc [^\r\n]+", entry["rustc_version"])
                or entry["build_command"] != f"cargo build --release --locked --bin git-locks-preview --target {target}"):
            raise ValueError(f"invalid Rust candidate metadata for {target}")
        binary = (directory / "git-locks-preview").read_bytes()
        if not binary:
            raise ValueError(f"empty Rust candidate for {target}")
        records[target] = (entry, binary)
    ordered = [records[target] for target in RUST_TARGETS if target in records]
    return [entry for entry, _ in ordered], {entry["filename"]: binary for entry, binary in ordered}


def prepare(source: str, output: Path, candidates: list[Path]) -> None:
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
    entries, binaries = rust_candidates(source, candidates)
    if entries:
        manifest["rust_candidates"] = entries
    payloads = {
        "git-locks": program + f"# git-locks-release-source: {source}\n".encode(),
        "git-locks.schema.json": (ROOT / "schema/git-locks.schema.json").read_bytes(),
        "release-manifest.json": (json.dumps(manifest, indent=2) + "\n").encode(),
        **binaries,
    }
    output.mkdir()
    for name, data in payloads.items():
        (output / name).write_bytes(data)
    for name in ("git-locks", *binaries):
        (output / name).chmod(0o755)
    (output / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256(data).hexdigest()}  {name}\n"
        for name, data in payloads.items()
    ))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, help="full Git commit of the build")
    parser.add_argument("--output", type=Path, required=True, help="new artifact directory")
    parser.add_argument("--rust-candidate", type=Path, action="append", default=[], help="directory from a Rust target build")
    args = parser.parse_args()
    try:
        prepare(args.source, args.output, args.rust_candidate)
    except (OSError, ValueError) as error:
        parser.exit(1, f"release-artifacts: {error}\n")


if __name__ == "__main__":
    main()
