"""Check a proof-only OIDC signature and exercise the exact signed source tarball."""

import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import unittest

root = Path(__file__).resolve().parent
fixtures = runpy.run_path(str(root / "test/publication-guard-artifact.py"))
production_identity = "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
proof_identity = os.environ["PROOF_IDENTITY"]
source = os.environ["PROOF_SOURCE"]
version = os.environ["PROOF_VERSION"]
target = subprocess.check_output(["rustc", "+1.96.0", "-vV"], text=True).split("host: ")[1].splitlines()[0]
assert target == fixtures["TARGET"], target
print(subprocess.check_output(["git", "--version"], text=True).strip())
test = unittest.TestCase()


def verify(assets, identity=proof_identity, release_source=source, release_target=target):
    return subprocess.run(
        [
            "python3", str(root / "scripts/publication-guard-artifacts.py"), "verify",
            "--source", release_source, "--version", version, "--target", release_target,
            "--identity", identity, "--assets", str(assets),
        ],
        text=True,
        capture_output=True,
        check=False,
    )


def refused(result, *expected):
    text = result.stderr + result.stdout
    test.assertNotEqual(result.returncode, 0, text)
    if expected:
        test.assertTrue(any(item in text for item in expected), text)


with tempfile.TemporaryDirectory() as temporary:
    scratch = Path(temporary)
    assets = scratch / "candidate"
    shutil.copytree(root / "assets", assets)
    result = verify(assets)
    test.assertEqual(result.returncode, 0, result.stderr)
    print(result.stdout, end="")
    fixtures["exercise_consumer"](test, assets / fixtures["ARCHIVE"], scratch)
    print("PASS: real signed package builds offline, commits and refuses unsupported backend")
    refused(verify(assets, identity=production_identity), "expected SAN", "certificate identity")
    refused(verify(assets, release_source="d" * 40), "does not match the pinned release")
    refused(verify(assets, release_target="aarch64-unknown-linux-gnu"), "unsupported target")
    artifact = assets / fixtures["ARCHIVE"]
    data = artifact.read_bytes()
    artifact.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
    refused(verify(assets), "checksum mismatch")
    artifact.unlink()
    refused(verify(assets), fixtures["ARCHIVE"])
    print("PASS: production identity, wrong source or target, wrong digest and missing package all refused")
