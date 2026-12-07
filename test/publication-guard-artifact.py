"""Exercise release assembly and a clean Cargo PublicationGuard consumer."""

import hashlib
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import unittest
from pathlib import Path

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
        self.assertEqual(manifest["build_command"], "python3 scripts/publication-guard-artifacts.py pack")
        self.assertEqual(manifest["vendor_command"], "cargo vendor --locked --offline --versioned-dirs vendor")
        with (self.checkout / "rust-toolchain.toml").open("rb") as settings:
            self.assertEqual(manifest["rust_toolchain"], tomllib.load(settings)["toolchain"]["channel"])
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
            self.assertFalse(any(path.startswith(f"{PACKAGE}/crates/git-locks-core/src/bin/") for path in files))
            self.assertTrue(any(path.startswith(f"{PACKAGE}/vendor/libc-") for path in files))
            self.assertTrue(all("/.git/" not in path and "/target/" not in path for path in files))

    def test_stage_keeps_relative_output_in_the_callers_directory(self):
        scripts = self.checkout / "scripts"
        scripts.mkdir()
        stage = scripts / "stage-publication-guard.py"
        shutil.copyfile(ROOT / "scripts/stage-publication-guard.py", stage)
        shutil.copyfile(ASSEMBLER, scripts / ASSEMBLER.name)

        # Exercise the real packer. The signing stand-in ends the path check before OIDC and Docker.
        tools = self.scratch / "tools"
        tools.mkdir()
        cosign = tools / "cosign"
        cosign.write_text(
            f'#!/bin/sh\n[ "$1" = sign-blob ] && [ -f "{CHECKSUMS}" ] || exit 3\n'
            'echo "signer reached staged checksums" >&2\nexit 91\n'
        )
        cosign.chmod(0o755)

        caller = self.scratch / "external caller"
        caller.mkdir()
        result = run(
            "python3", str(stage), "--source", self.commit, "--version", VERSION,
            "--output", "relative package",
            cwd=caller, env=os.environ | {"PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"},
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("signer reached staged checksums", result.stderr)
        self.assertTrue((caller / "relative package" / ARCHIVE).is_file())
        self.assertFalse((self.checkout / "relative package").exists())

    def test_verifier_refuses_a_wrong_digest_absent_package_and_other_target(self):
        assets = self.scratch / "signed test assets"
        result = self.pack(assets)
        self.assertEqual(result.returncode, 0, result.stderr)
        tools = self.scratch / "tools"
        tools.mkdir()
        cosign = tools / "cosign"
        identity = "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
        cosign.write_text(
            '#!/bin/sh\n[ "$#" = 8 ] && [ "$1" = verify-blob ] && '
            '[ "$2" = --bundle ] && [ -f "$3" ] && '
            f'[ "$4" = --certificate-identity ] && [ "$5" = "{identity}" ] && '
            '[ "$6" = --certificate-oidc-issuer ] && [ "$7" = https://token.actions.githubusercontent.com ] && '
            f'[ "$8" = {CHECKSUMS} ]\n'
        )
        cosign.chmod(0o755)
        (assets / f"{CHECKSUMS}.sigstore.json").touch()
        env = os.environ | {"PATH": f"{tools}{os.pathsep}{os.environ['PATH']}"}

        def verify(target):
            return run(
                "python3", str(ASSEMBLER), "verify", "--source", self.commit, "--version", VERSION,
                "--target", target, "--assets", str(assets), cwd=self.scratch, env=env,
            )

        result = verify(TARGET)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(TARGET, result.stdout)
        result = verify("aarch64-unknown-linux-gnu")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported target", result.stderr)
        package = assets / ARCHIVE
        original = package.read_bytes()
        package.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        result = verify(TARGET)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum mismatch", result.stderr)
        package.unlink()
        result = verify(TARGET)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(ARCHIVE, result.stderr)


    def test_external_cargo_consumer_commits_and_refuses_unsupported_backend_offline(self):
        artifacts = self.scratch / "candidate release"
        result = self.pack(artifacts)
        self.assertEqual(result.returncode, 0, result.stderr)
        exercise_consumer(self, artifacts / ARCHIVE, self.scratch)


def exercise_consumer(test, archive_path, scratch):
    with tarfile.open(archive_path) as archive:
        archive.extractall(scratch, filter="data")
    package = scratch / PACKAGE
    consumer = scratch / "clean consumer"
    consumer.mkdir()
    (consumer / "Cargo.toml").write_text(
        '[package]\nname = "publication-guard-consumer"\nversion = "0.0.0"\nedition = "2024"\n'
        '[dependencies]\ngit-locks-core = { path = "../git-locks-publication-guard/crates/git-locks-core" }\n'
    )
    src = consumer / "src"
    src.mkdir()
    shutil.copyfile(ROOT / "test/publication-guard-consumer.rs", src / "main.rs")

    environment = os.environ | {
        "CARGO_HOME": str(scratch / "empty-cargo-home"),
        "CARGO_TARGET_DIR": str(scratch / "clean-target"),
    }
    with (package / "rust-toolchain.toml").open("rb") as settings:
        toolchain = tomllib.load(settings)["toolchain"]["channel"]
    cargo = ("cargo", f"+{toolchain}", "--config", str(package / ".cargo/config.toml"))
    for command in (("generate-lockfile", "--offline"), ("build", "--locked", "--offline")):
        result = run(*cargo, *command, cwd=consumer, env=environment)
        test.assertEqual(result.returncode, 0, result.stderr)

    binary = scratch / "clean-target/debug/publication-guard-consumer"
    supported = scratch / "files repository"
    result = run("git", "init", "-q", str(supported), cwd=scratch)
    test.assertEqual(result.returncode, 0, result.stderr)
    result = run("git", "-c", "user.name=Consumer", "-c", "user.email=test@example.invalid",
                 "commit", "--allow-empty", "--no-gpg-sign", "-qm", "input", cwd=supported)
    test.assertEqual(result.returncode, 0, result.stderr)
    head = run("git", "rev-parse", "HEAD", cwd=supported)
    test.assertEqual(head.returncode, 0, head.stderr)
    result = run(binary, str(supported), head.stdout.strip(), cwd=consumer)
    test.assertEqual(result.returncode, 0, result.stderr)
    committed = run("git", "rev-parse", "refs/test/consumer", cwd=supported)
    test.assertEqual(committed.returncode, 0, committed.stderr)
    test.assertEqual(committed.stdout, head.stdout)
    claims = run("git", "for-each-ref", "refs/git-locks-publication/", cwd=supported)
    test.assertEqual(claims.returncode, 0, claims.stderr)
    test.assertEqual(claims.stdout, "")

    unsupported = scratch / "reftable repository"
    result = run("git", "init", "-q", "--ref-format=reftable", str(unsupported), cwd=scratch)
    if result.returncode != 0:
        # Git before reftable support can still exercise rejection of unsupported format metadata.
        result = run("git", "init", "-q", str(unsupported), cwd=scratch)
        test.assertEqual(result.returncode, 0, result.stderr)
        result = run("git", "config", "extensions.refStorage", "reftable", cwd=unsupported)
        test.assertEqual(result.returncode, 0, result.stderr)
    inventories = (("for-each-ref",), ("cat-file", "--batch-all-objects", "--batch-check"))
    result = run(binary, str(unsupported), cwd=consumer)
    test.assertEqual(result.returncode, 0, result.stderr)
    for command in inventories:
        inventory = run("git", *command, cwd=unsupported)
        test.assertEqual(inventory.returncode, 0, inventory.stderr)
        test.assertEqual(inventory.stdout, "")

if __name__ == "__main__":
    hosted_root = Path("/__w/locks/locks")
    hosted_workspace = os.environ.get("GITHUB_WORKSPACE") == str(hosted_root) and ROOT == hosted_root
    if not (
        Path("/.dockerenv").is_file()
        and os.environ.get("CARGO_NET_OFFLINE") == "true"
        and (ROOT == Path("/work") or hosted_workspace)
    ):
        raise SystemExit("HOST EXECUTION PROHIBITED: run the consumer test in the guarded offline Rust runner.")
    unittest.main()
