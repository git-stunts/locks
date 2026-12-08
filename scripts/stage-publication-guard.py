"""Sign four staging files and exercise them in a fresh offline Cargo consumer."""

import argparse
import os
import runpy
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSEMBLER = ROOT / "scripts/publication-guard-artifacts.py"
CONSUMER_TEST = Path("test/publication-guard-artifact.py")
CONSUMER_SOURCE = Path("test/publication-guard-consumer.rs")
STAGER = Path("scripts/stage-publication-guard.py")
ASSETS = ("publication-guard-source.tar.gz", "publication-guard-manifest.json",
          "publication-guard-SHA256SUMS", "publication-guard-SHA256SUMS.sigstore.json")
RUST_IMAGE = "rust@sha256:58fe97504a0e4cbba5d85599619a589923d3e779472a6fb0840d58d1c4ba99d7"
PRODUCTION_IDENTITY = "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
TRUST_ROOT = ".sigstore/root/tuf-repo-cdn.sigstore.dev/targets/trusted_root.json"
COSIGN_WRAPPER = """#!/bin/sh
verb="$1"
shift
exec /proof/cosign-linux-amd64 "$verb" --trusted-root /proof/trusted_root.json "$@"
"""


def copy(source: Path, destination: Path, mode: int = 0o644) -> None:
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(mode)


def stage(source: str, version: str, output: Path, identity: str) -> None:
    output = output.resolve()
    subprocess.run([
        "python3", str(ASSEMBLER), "pack", "--source", source, "--version", version, "--output", str(output),
    ], cwd=ROOT, check=True)
    subprocess.run([
        "cosign", "sign-blob", "--yes", "--bundle", ASSETS[3], ASSETS[2],
    ], cwd=output, check=True)

    if set(ASSETS) != {path.name for path in output.iterdir()}:
        raise ValueError("staging requires exactly four PublicationGuard files")
    subprocess.run(["cosign", "initialize"], check=True)
    cosign = shutil.which("cosign")
    if cosign is None:
        raise ValueError("Cosign is required")

    with tempfile.TemporaryDirectory(prefix="publication-guard-stage-") as directory:
        context = Path(directory)
        for name in ASSETS:
            copy(output / name, context / "assets" / name)
        for path in (ASSEMBLER.relative_to(ROOT), CONSUMER_TEST, CONSUMER_SOURCE, STAGER):
            copy(ROOT / path, context / path)
        copy(Path.home() / TRUST_ROOT, context / "trusted_root.json")
        copy(Path(cosign), context / "cosign-linux-amd64", mode=0o755)
        (context / "cosign").write_text(COSIGN_WRAPPER)
        (context / "Dockerfile").write_text(
            f"FROM {RUST_IMAGE}\nCOPY . /proof\nCOPY --chmod=0755 cosign /usr/local/bin/cosign\n"
        )
        image = subprocess.check_output(
            ["docker", "build", "--quiet", "--network", "none", str(context)], text=True,
        ).strip()
        subprocess.run([
            "docker", "run", "--rm", "--network", "none", "--read-only", "--cap-drop", "ALL",
            "--security-opt", "no-new-privileges", "--user", "65534:65534", "--cpus", "2",
            "--memory", "2g", "--pids-limit", "256", "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=512m",
            "--env", "HOME=/tmp", "--env", "CARGO_NET_OFFLINE=true", image,
            "python3", f"/proof/{STAGER}", "--verify-only", "--source", source,
            "--version", version, "--output", "/proof/assets", "--identity", identity,
        ], check=True)

    print((output / ASSETS[2]).read_text(), end="")
    print(f"Staged verified PublicationGuard v{version} from {source}", flush=True)


def verify_in_container(source: str, version: str, assets: Path, identity: str) -> None:
    if not (
        ROOT == Path("/proof")
        and Path("/.dockerenv").is_file()
        and os.geteuid() != 0
        and os.environ.get("CARGO_NET_OFFLINE") == "true"
        and {link.name for link in Path("/sys/class/net").iterdir()} == {"lo"}
    ):
        raise ValueError("no isolated offline Docker consumer")
    toolchain = subprocess.check_output(["rustc", "-vV"], text=True)
    target = next(line.split(maxsplit=1)[1] for line in toolchain.splitlines() if line.startswith("host: "))
    subprocess.run([
        "python3", str(ASSEMBLER), "verify", "--source", source, "--version", version,
        "--target", target, "--assets", str(assets), "--identity", identity,
    ], check=True)
    fixtures = runpy.run_path(str(ROOT / CONSUMER_TEST))
    with tempfile.TemporaryDirectory(prefix="publication-guard-consumer-") as directory:
        fixtures["exercise_consumer"](unittest.TestCase(), assets / ASSETS[0], Path(directory))
    print("PASS: verified staged archive built offline, committed, and refused unsupported backend", flush=True)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--identity", default=PRODUCTION_IDENTITY, help="override only for a signing rehearsal")
    parser.add_argument("--verify-only", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    try:
        if args.verify_only:
            verify_in_container(args.source, args.version, args.output, args.identity)
        else:
            stage(args.source, args.version, args.output, args.identity)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"stage-publication-guard: {error}\n")


if __name__ == "__main__":
    main()
