"""Pack or verify the signed Git Locks PublicationGuard source artifact."""

import argparse
import gzip
import hashlib
import json
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
from pathlib import Path

ARCHIVE = "publication-guard-source.tar.gz"
MANIFEST = "publication-guard-manifest.json"
CHECKSUMS = "publication-guard-SHA256SUMS"
PACKAGE = "git-locks-publication-guard"
TARGET = "x86_64-unknown-linux-gnu"
IDENTITY = "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
ISSUER = "https://token.actions.githubusercontent.com"
SOURCE_PATHS = (
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE", "NOTICE",
    "crates/git-locks-core/Cargo.toml", "crates/git-locks-core/src",
    ":(exclude)crates/git-locks-core/src/bin",
)
VENDOR_COMMAND = ("cargo", "vendor", "--locked", "--offline", "--versioned-dirs", "vendor")


def manifest_for(source: str, version: str, digest: str, toolchain: str) -> dict[str, str]:
    return {
        "format": "git-locks-publication-guard-source/1",
        "artifact": ARCHIVE,
        "artifact_sha256": digest,
        "source_commit": source,
        "version": version,
        "target": TARGET,
        "git_ref_backend": "files",
        "rust_toolchain": toolchain,
        "build_command": "python3 scripts/publication-guard-artifacts.py pack",
        "vendor_command": " ".join(VENDOR_COMMAND),
    }


def checksum_line(path: Path) -> str:
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    return f"{digest}  {path.name}\n"


def write_archive(package: Path, destination: Path) -> None:
    with (
        destination.open("wb") as output,
        gzip.GzipFile(filename="", fileobj=output, mode="wb", mtime=0) as compressed,
        tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as archive,
    ):
        for path in sorted(package.rglob("*")):
            entry = archive.gettarinfo(str(path), arcname=str(path.relative_to(package.parent)))
            if not entry.isfile() and not entry.isdir():
                raise ValueError(f"unsupported package member: {entry.name}")
            entry.uid = entry.gid = entry.mtime = 0
            entry.uname = entry.gname = ""
            entry.mode = 0o755 if entry.isdir() or entry.mode & 0o111 else 0o644
            if entry.isfile():
                with path.open("rb") as content:
                    archive.addfile(entry, content)
            else:
                archive.addfile(entry)


def pack(source: str, version: str, output: Path) -> None:
    current = subprocess.check_output(["git", "rev-parse", "--verify", "HEAD"], text=True).strip()
    if current != source:
        raise ValueError("source commit must equal the checked-out commit")
    with tempfile.TemporaryDirectory() as working:
        scratch = Path(working)
        tree = scratch / "source.tar"
        subprocess.run(
            ["git", "archive", "--format=tar", f"--prefix={PACKAGE}/", f"--output={tree}", source, *SOURCE_PATHS],
            check=True,
        )
        with tarfile.open(tree) as archive:
            if not all(entry.isfile() or entry.isdir() for entry in archive.getmembers()):
                raise ValueError("source tree contains a non-regular entry")
            archive.extractall(scratch, filter="data")
        package = scratch / PACKAGE
        cargo_config = subprocess.check_output(VENDOR_COMMAND, cwd=package, text=True)
        config = package / ".cargo"
        config.mkdir()
        (config / "config.toml").write_text(cargo_config)
        packed = scratch / ARCHIVE
        write_archive(package, packed)
        manifest = scratch / MANIFEST
        digest = hashlib.sha256(packed.read_bytes()).hexdigest()
        with (package / "rust-toolchain.toml").open("rb") as settings:
            toolchain = tomllib.load(settings)["toolchain"]["channel"]
        manifest.write_text(json.dumps(manifest_for(source, version, digest, toolchain), indent=2) + "\n")
        checksums = checksum_line(packed) + checksum_line(manifest)
        output.mkdir()
        shutil.copyfile(packed, output / ARCHIVE)
        shutil.copyfile(manifest, output / MANIFEST)
        (output / CHECKSUMS).write_text(checksums)


def verify(source: str, version: str, target: str, assets: Path, identity: str) -> None:
    if target != TARGET:
        raise ValueError(f"unsupported target: {target}")
    subprocess.run(
        [
            "cosign", "verify-blob", "--bundle", f"{CHECKSUMS}.sigstore.json",
            "--certificate-identity", identity, "--certificate-oidc-issuer", ISSUER, CHECKSUMS,
        ],
        cwd=assets,
        check=True,
    )
    archive = assets / ARCHIVE
    manifest = assets / MANIFEST
    if (assets / CHECKSUMS).read_text() != checksum_line(archive) + checksum_line(manifest):
        raise ValueError("publication guard checksum mismatch")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    with tarfile.open(archive) as package:
        settings = package.extractfile(f"{PACKAGE}/rust-toolchain.toml")
        if settings is None:
            raise ValueError("publication guard package has no pinned Rust toolchain")
        with settings:
            toolchain = tomllib.load(settings)["toolchain"]["channel"]
    if json.loads(manifest.read_text()) != manifest_for(source, version, digest, toolchain):
        raise ValueError("publication guard manifest does not match the pinned release")
    print(f"Verified Git Locks PublicationGuard v{version} from {source} for {target}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    pack_command = commands.add_parser("pack")
    verify_command = commands.add_parser("verify")
    for command in (pack_command, verify_command):
        command.add_argument("--source", required=True, help="exact source commit of the release")
        command.add_argument("--version", required=True, help="release version")
    pack_command.add_argument("--output", type=Path, required=True)
    verify_command.add_argument("--assets", type=Path, required=True)
    verify_command.add_argument("--target", required=True)
    verify_command.add_argument("--identity", default=IDENTITY, help="trusted signing workflow identity")
    args = parser.parse_args()
    try:
        if not re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", args.source):
            raise ValueError("source must be a full Git object ID")
        if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", args.version):
            raise ValueError("version must be a numeric semantic version")
        if args.command == "pack":
            pack(args.source, args.version, args.output)
        else:
            verify(args.source, args.version, args.target, args.assets, args.identity)
    except (KeyError, OSError, ValueError, subprocess.CalledProcessError, tarfile.TarError) as error:
        parser.exit(1, f"publication-guard-artifacts: {error}\n")


if __name__ == "__main__":
    main()
