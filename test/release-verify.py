"""Guarded consumer tests for the signed release's artifact contract."""

import hashlib
import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import yaml
from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parent.parent
SOURCE = "1234567890abcdef1234567890abcdef12345678"
IDENTITY = "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
ISSUER = "https://token.actions.githubusercontent.com"
ASSETS = ("git-locks", "git-locks.schema.json", "release-manifest.json")


def run(*command, cwd=None, env=None):
    return subprocess.run(command, cwd=cwd, env=env, text=True, capture_output=True, check=False)


def verify_block():
    document = (ROOT / "README.md").read_text()
    section = re.search(
        r"<!-- begin release verification -->\n\x60\x60\x60sh\n(.*?)\x60\x60\x60\n<!-- end release verification -->",
        document,
        re.DOTALL,
    )
    if section is None:
        raise AssertionError("README must provide an executable release verification block")
    return section.group(1)


class ReleaseVerification(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.home = Path(self.scratch.name)
        self.assets = self.home / "consumer with spaces"
        prepared = run(
            "python3", str(ROOT / "scripts/release-artifacts.py"),
            "--source", SOURCE, "--output", str(self.assets), cwd=ROOT,
        )
        self.assertEqual(prepared.returncode, 0, prepared.stderr)
        self.tools = self.home / "tools"
        self.tools.mkdir()
        shim = self.tools / "cosign"
        shim.write_text(
            "#!/usr/bin/env python3\n"
            "import json, pathlib, sys\n"
            "bundle = pathlib.Path('SHA256SUMS.sigstore.json')\n"
            "if not bundle.is_file(): sys.exit('missing test signature')\n"
            "data = json.loads(bundle.read_text())\n"
            "expected = ['verify-blob', '--bundle', bundle.name, '--certificate-identity',\n"
            "            data['identity'], '--certificate-oidc-issuer', data['issuer'], 'SHA256SUMS']\n"
            "if sys.argv[1:] != expected: sys.exit('test signature identity mismatch')\n"
        )
        shim.chmod(0o755)
        self.env = os.environ | {"PATH": f"{self.tools}{os.pathsep}{os.environ['PATH']}"}
        self.bundle = self.assets / "SHA256SUMS.sigstore.json"
        self.bundle.write_text(json.dumps({"identity": IDENTITY, "issuer": ISSUER}))

    def verify(self):
        return run("sh", "-c", verify_block(), "verify-git-locks.sh", IDENTITY, cwd=self.assets, env=self.env)

    def test_consumer_uses_the_readme_and_manifest_matches_its_schema(self):
        manifest = json.loads((self.assets / "release-manifest.json").read_text())
        schema = json.loads((ROOT / "schema/release-manifest.schema.json").read_text())
        Draft202012Validator.check_schema(schema)
        Draft202012Validator(schema).validate(manifest)
        self.assertEqual(manifest["source_commit"], SOURCE)
        self.assertEqual(manifest["build_command"], "make build")
        self.assertEqual(manifest["bash_floor"], "4.4")
        self.assertIn(f"sh verify-git-locks.sh '{IDENTITY}'", (ROOT / "README.md").read_text())
        result = self.verify()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_each_tampered_asset_is_refused(self):
        for name in ASSETS[:2]:
            with self.subTest(name=name):
                target = self.assets / name
                before = target.read_bytes()
                target.write_bytes(before[:-1] + bytes([before[-1] ^ 1]))
                self.assertNotEqual(self.verify().returncode, 0)
                target.write_bytes(before)

    def test_signed_manifest_cannot_disagree_with_embedded_source(self):
        path = self.assets / "release-manifest.json"
        manifest = json.loads(path.read_text())
        manifest["source_commit"] = "b" * 40
        path.write_text(json.dumps(manifest) + "\n")
        sums = self.assets / "SHA256SUMS"
        sums.write_text("".join(
            f"{hashlib.sha256((self.assets / name).read_bytes()).hexdigest()}  {name}\n"
            for name in ASSETS
        ))
        result = self.verify()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("source", result.stderr)

    def test_missing_signature_and_wrong_identity_are_refused(self):
        other = self.bundle.with_suffix(".held")
        shutil.move(self.bundle, other)
        self.assertNotEqual(self.verify().returncode, 0)
        self.bundle.write_text(json.dumps({"identity": IDENTITY + "-other", "issuer": ISSUER}))
        self.assertNotEqual(self.verify().returncode, 0)


class ReleaseWorkflow(unittest.TestCase):
    def test_publication_extracts_only_the_requested_changelog_section(self):
        workflow = yaml.load((ROOT / ".github/workflows/ci.yml").read_text(), Loader=yaml.BaseLoader)
        publish, = (
            step["run"] for step in workflow["jobs"]["release"]["steps"]
            if "gh release create" in step.get("run", "")
        )
        preflight, before_write, _ = publish.partition("\ngit config ")
        self.assertTrue(before_write, "isolate changelog validation before Git writes")
        changelog = (
            "## [0.11.0]\nNext release\n"
            "## [0x10x0]\nSimilar heading\n"
            "## [0.10.0] - YYYY-MM-DD\nRequested release\n"
            "## [0.9.0]\nPrevious release\n"
        )
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "CHANGELOG.md").write_text(changelog)
            for version in ("0.10.0", "0.10.1"):
                with self.subTest(version=version):
                    result = run(
                        "bash", "-c", preflight + '\nprintf "%s\\n" "$notes"\n',
                        cwd=directory,
                        env=os.environ | {"RELEASE_VERSION": version, "RUNNER_TEMP": directory},
                    )
                    if version == "0.10.0":
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertEqual(result.stdout, "Requested release\n")
                    else:
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn("CHANGELOG.md has no section for 0.10.1", result.stdout)

    def test_signs_and_verifies_before_publication_with_release_only_oidc(self):
        workflow = yaml.load((ROOT / ".github/workflows/ci.yml").read_text(), Loader=yaml.BaseLoader)
        enabled = [
            name for name, job in workflow["jobs"].items()
            if job.get("permissions", {}).get("id-token") == "write"
        ]
        self.assertEqual(enabled, ["release"])
        self.assertNotEqual(workflow.get("permissions", {}).get("id-token"), "write")
        release = workflow["jobs"]["release"]
        self.assertEqual(
            release["if"], "github.event_name == 'push' && github.ref == 'refs/heads/main'",
        )
        steps = release["steps"]
        sign, = (index for index, step in enumerate(steps) if "cosign sign-blob" in step.get("run", ""))
        publish, = (index for index, step in enumerate(steps) if "gh release create" in step.get("run", ""))
        self.assertLess(sign, publish)
        self.assertIn("cosign verify-blob", steps[sign]["run"])
        self.assertIn(IDENTITY, steps[sign]["run"])
        self.assertIn(ISSUER, steps[sign]["run"])
        self.assertIn('SHA256SUMS.sigstore.json', steps[publish]["run"])
        prepare = steps[sign]
        self.assertEqual(prepare["if"], "steps.release_version.outputs.tag != ''")
        self.assertEqual(steps[publish]["if"], prepare["if"])
        self.assertIn("publication-guard-artifacts.py pack", prepare["run"])
        self.assertIn("publication-guard-artifacts.py verify", prepare["run"])
        for name in (
            "publication-guard-source.tar.gz", "publication-guard-manifest.json",
            "publication-guard-SHA256SUMS", "publication-guard-SHA256SUMS.sigstore.json",
        ):
            self.assertIn(f'"$guard_assets/{name}"', steps[publish]["run"])


if __name__ == "__main__":
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    unittest.main()
