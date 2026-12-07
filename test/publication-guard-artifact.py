"""Exercise release assembly and a clean Cargo PublicationGuard consumer."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent
ASSEMBLER = ROOT / "scripts/publication-guard-artifacts.py"
VERSION = "0.0.0"
TARGET = "x86_64-unknown-linux-gnu"
ARCHIVE = "publication-guard-source.tar.gz"
MANIFEST = "publication-guard-manifest.json"
CHECKSUMS = "publication-guard-SHA256SUMS"
PACKAGE = "git-locks-publication-guard"
SOURCE_INPUTS = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "LICENSE", "NOTICE", "crates")


def run(*command, cwd, env=None):
    return subprocess.run(command, cwd=cwd, env=env, text=True, capture_output=True, check=False)


class PublicationGuardArtifact(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.scratch = Path(scratch.name)
        self.checkout = self.scratch / "source"
        self.checkout.mkdir()
        for name in SOURCE_INPUTS:
            origin = ROOT / name
            destination = self.checkout / name
            if origin.is_dir():
                shutil.copytree(origin, destination)
            else:
                shutil.copyfile(origin, destination)
        self.git("init", "-q")
        self.git("add", ".")
        self.git("-c", "user.name=Release Test", "-c", "user.email=test@example.invalid",
                 "commit", "--no-gpg-sign", "-qm", "source fixture")
        self.commit = self.git("rev-parse", "HEAD")

    def git(self, *args):
        result = run("git", *args, cwd=self.checkout)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.strip()

    def pack(self, destination):
        return run(
            "python3", str(ASSEMBLER), "pack", "--source", self.commit, "--version", VERSION,
            "--output", str(destination), cwd=self.checkout,
        )

    def test_package_is_reproducible_and_pins_its_committed_build_inputs(self):
        first = self.scratch / "first build"
        second = self.scratch / "second build"
        for destination in (first, second):
            result = self.pack(destination)
            self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(sorted(path.name for path in first.iterdir()), sorted((ARCHIVE, MANIFEST, CHECKSUMS)))
        for name in (ARCHIVE, MANIFEST, CHECKSUMS):
            self.assertEqual((first / name).read_bytes(), (second / name).read_bytes())

        manifest = json.loads((first / MANIFEST).read_text())
        self.assertEqual(manifest["source_commit"], self.commit)
        self.assertEqual(manifest["version"], VERSION)
        self.assertEqual(manifest["target"], TARGET)
        self.assertEqual(manifest["git_ref_backend"], "files")
        self.assertEqual(manifest["artifact"], ARCHIVE)
        self.assertEqual(manifest["artifact_sha256"], hashlib.sha256((first / ARCHIVE).read_bytes()).hexdigest())
        self.assertEqual(
            (first / CHECKSUMS).read_text().splitlines(),
            [f"{hashlib.sha256((first / name).read_bytes()).hexdigest()}  {name}" for name in (ARCHIVE, MANIFEST)],
        )
        with tarfile.open(first / ARCHIVE) as package:
            files = set(package.getnames())
            self.assertTrue(all(not member.issym() and not member.islnk() for member in package.getmembers()))
            self.assertIn(f"{PACKAGE}/Cargo.lock", files)
            self.assertIn(f"{PACKAGE}/.cargo/config.toml", files)
            self.assertIn(f"{PACKAGE}/crates/git-locks-core/src/publication_guard.rs", files)
            self.assertTrue(any(path.startswith(f"{PACKAGE}/vendor/libc-") for path in files))
            self.assertTrue(all("/.git/" not in path and "/target/" not in path for path in files))


if __name__ == "__main__":
    if not (Path("/.dockerenv").is_file() and os.environ.get("CARGO_NET_OFFLINE") == "true"):
        raise SystemExit("Run the consumer test in the guarded offline Rust runner.")
    unittest.main()
