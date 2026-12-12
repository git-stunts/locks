"""Guarded consumer tests for the signed release's artifact contract."""

import hashlib
import json
import os
import re
import runpy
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
RUST_TARGETS = ("x86_64-unknown-linux-gnu", "aarch64-apple-darwin")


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

    def rust_inventory(self, targets, source=SOURCE):
        path = self.assets / "release-manifest.json"
        manifest = json.loads(path.read_text())
        entries = []
        for target in targets:
            name = f"git-locks-preview-{target}"
            (self.assets / name).write_bytes(f"test candidate for {target}\n".encode())
            entries.append({
                "filename": name,
                "target": target,
                "rustc_version": "rustc 1.96.0 (4c9b5df 2026-05-25)",
                "cargo_lock_sha256": hashlib.sha256((ROOT / "Cargo.lock").read_bytes()).hexdigest(),
                "source_commit": source,
                "build_command": f"cargo build --release --locked --bin git-locks-preview --target {target}",
            })
        manifest["rust_candidates"] = entries
        path.write_text(json.dumps(manifest) + "\n")
        (self.assets / "SHA256SUMS").write_text("".join(
            f"{hashlib.sha256((self.assets / name).read_bytes()).hexdigest()}  {name}\n"
            for name in (*ASSETS, *(entry["filename"] for entry in entries))
        ))
        return manifest

    def test_one_signed_inventory_verifies_bash_and_each_rust_candidate(self):
        manifest = self.rust_inventory(RUST_TARGETS)
        schema = json.loads((ROOT / "schema/release-manifest.schema.json").read_text())
        Draft202012Validator(schema).validate(manifest)
        verified = self.verify()
        self.assertEqual(verified.returncode, 0, verified.stderr)
        for entry in manifest["rust_candidates"]:
            with self.subTest(target=entry["target"]):
                candidate = self.assets / entry["filename"]
                original = candidate.read_bytes()
                candidate.write_bytes(bytes([original[0] ^ 1]) + original[1:])
                self.assertIn("checksum mismatch", self.verify().stderr)
                candidate.write_bytes(original)

    def test_one_target_inventory_verifies_for_either_supported_target(self):
        schema = json.loads((ROOT / "schema/release-manifest.schema.json").read_text())
        for target in RUST_TARGETS:
            with self.subTest(target=target):
                manifest = self.rust_inventory([target])
                Draft202012Validator(schema).validate(manifest)
                result = self.verify()
                self.assertEqual(result.returncode, 0, result.stderr)
                (self.assets / manifest["rust_candidates"][0]["filename"]).unlink()

    def linux_bundle(self, source=SOURCE):
        target = RUST_TARGETS[0]
        self.rust_inventory([target], source)
        binary = self.assets / f"git-locks-preview-{target}"
        original = binary.read_bytes()
        linux = b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00" + bytes(44)
        binary.write_bytes(linux)
        binary.chmod(0o755)
        sums = self.assets / "SHA256SUMS"
        sha = hashlib.sha256(linux).hexdigest()
        sums.write_text(sums.read_text().replace(hashlib.sha256(original).hexdigest(), sha))
        trust = self.tools / "trusted_root.json"
        trust.write_text('{}\n')
        cosign = self.tools / "parity-cosign"
        cosign.write_text(
            '#!/bin/sh\n'
            '[ "$1" = verify-blob ] && [ "$2" = --trusted-root ] && [ "$3" = "$PARITY_SIGSTORE_ROOT" ] || exit 1\n'
            'if [ -n "$PARITY_TEST_VERIFY_MARKER" ]; then touch "$PARITY_TEST_VERIFY_MARKER"; fi\n'
            'if [ -n "$PARITY_TEST_ROTATE_ROOT" ]; then\n'
            '  printf changed > "$PARITY_TEST_ROTATE_ROOT"\n'
            '  grep -qx "{}" "$3" || exit 1\n'
            'fi\n'
            'shift 3\n'
            f'exec "{self.tools / "cosign"}" verify-blob "$@"\n',
        )
        cosign.chmod(0o755)
        return binary, linux, sha, trust, cosign

    def test_signed_launcher_admits_only_clean_source_and_stages_download_mode(self):
        checkout = self.home / "checkout"
        for name in ("scripts/signed-parity-input.py", "README.md", "bin/git-locks",
                     "schema/git-locks.schema.json", "Cargo.lock", "scripts/evidence_integrity.py",
                     "schema/evidence-receipt.schema.json"):
            dest = checkout / name
            dest.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(ROOT / name, dest)
        recipe = checkout / 'scripts/docker/Dockerfile'
        recipe.parent.mkdir()
        recipe.write_text('FROM scratch\n')
        fixture = checkout / 'fixture.py'
        fixture.write_text('committed fixture\n')
        shutil.copyfile(ROOT / 'scripts/docker-run.py', checkout / 'scripts/archive.py')
        (checkout / ".gitignore").write_text(".test-results/\n")
        (checkout / "scripts/docker-run.py").write_text(
            "import hashlib, io, json, os, pathlib, runpy, sys, tarfile\n"
            "_, rev, stage = sys.argv[1:4]\n"
            "assert sys.argv[1] == '--signed-source'\n"
            "fixture = pathlib.Path('fixture.py')\n"
            "recipe = pathlib.Path('scripts/docker/Dockerfile')\n"
            "recipe.write_text('changed recipe\\n')\n"
            "fixture.write_text('later edit\\n')\n"
            "try:\n"
            "    runner = runpy.run_path('scripts/archive.py')\n"
            "    controls = pathlib.Path(__file__).resolve().parents[1]\n"
            "    assert (controls / 'cosign').is_file()\n"
            "    assert (pathlib.Path('.test-results') / stage / 'verification.json').is_file()\n"
            "    with tarfile.open(fileobj=io.BytesIO(runner['source_archive']())) as ordinary:\n"
            "        assert 'source/fixture.py' in ordinary.getnames()\n"
            "        assert not any(stage in name or controls.name in name for name in ordinary.getnames())\n"
            "    if os.environ.get('PARITY_TEST_WORKER_LIMIT'):\n"
            "        runner['signed_source_archive'].__globals__['SOURCE_LIMIT'] = int(os.environ['PARITY_TEST_WORKER_LIMIT'])\n"
            "    payload = runner['signed_source_archive'](rev, stage)\n"
            "    assert runner['worker_recipe'](payload) == b'FROM scratch\\n'\n"
            "    with tarfile.open(fileobj=io.BytesIO(payload)) as archive:\n"
            "        assert archive.extractfile('source/fixture.py').read() == b'committed fixture\\n'\n"
            "        assert archive.extractfile(f'source/{stage}/verification.json').read()\n"
            "    import fcntl, shutil, subprocess, types\n"
            "    from unittest.mock import patch\n"
            "    relocated = controls / 'scripts/real-driver.py'\n"
            "    shutil.copyfile('scripts/archive.py', relocated)\n"
            "    driver = runpy.run_path(str(relocated))\n"
            "    verify = driver['verify_exported_receipt']\n"
            "    verify.__globals__['ROOT'] = pathlib.Path.cwd()\n"
            "    evidence = controls / 'probe'\n"
            "    evidence.mkdir()\n"
            "    (evidence / 'log').write_bytes(b'ok')\n"
            "    files = {'log': hashlib.sha256(b'ok').hexdigest()}\n"
            "    receipt = dict(schema='git-locks-evidence-receipt/1', implementation='rust-candidate', source=dict(revision=rev, files=files), scripts={}, tools={}, fixture_seed=0, environment={}, artifacts=files)\n"
            "    manifest = evidence / 'receipt.json'\n"
            "    live = [pathlib.Path('scripts/evidence_integrity.py'), pathlib.Path('schema/evidence-receipt.schema.json')]\n"
            "    original = [path.read_bytes() for path in live]\n"
            "    try:\n"
            "        live[0].write_text(\"raise AssertionError('used live verifier')\")\n"
            "        live[1].write_text('{}')\n"
            "        manifest.write_text(json.dumps(receipt))\n"
            "        try: verify(evidence)\n"
            "        except RuntimeError as error: assert 'command' in str(error)\n"
            "        else: raise AssertionError('accepted invalid receipt')\n"
            "        receipt['command'] = ['test']\n"
            "        manifest.write_text(json.dumps(receipt))\n"
            "        verify(evidence)\n"
            "    finally:\n"
            "        for path, data in zip(live, original): path.write_bytes(data)\n"
            "    original_run = subprocess.run\n"
            "    class ReachedDocker(Exception): pass\n"
            "    def intercept(args, *a, **kw):\n"
            "        if args[:2] == ['docker', 'image']:\n"
            "            with open('.test-results/.run.lock', 'a') as lock:\n"
            "                try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)\n"
            "                except BlockingIOError: raise ReachedDocker\n"
            "                raise AssertionError('relocated driver did not hold the checkout lock')\n"
            "        return original_run(args, *a, **kw)\n"
            "    with patch.object(subprocess, 'run', intercept), patch.object(shutil, 'disk_usage', return_value=types.SimpleNamespace(free=2**45)):\n"
            "        try: runpy.run_path(str(relocated), run_name='__main__')\n"
            "        except ReachedDocker: pass\n"
            "        else: raise AssertionError('relocated driver did not finish archiving the signed stage')\n"
            "finally:\n"
            "    recipe.write_text('FROM scratch\\n')\n"
            "    fixture.write_text('committed fixture\\n')\n"
            "bundle = pathlib.Path('.test-results') / sys.argv[sys.argv.index('--signed-bundle') + 1]\n"
            "candidate = bundle / 'git-locks-preview-x86_64-unknown-linux-gnu'\n"
            "print(json.dumps([os.access(candidate, os.X_OK), hashlib.sha256(candidate.read_bytes()).hexdigest(), sys.argv[sys.argv.index('--output') + 1]]))\n"
        )
        for args in (("init", "-q"), ("add", "."), ("-c", "user.name=Tester", "-c", "user.email=test@example.org",
                    "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")):
            result = run("git", *args, cwd=checkout)
            self.assertEqual(result.returncode, 0, result.stderr)
        revision = run("git", "rev-parse", "HEAD", cwd=checkout).stdout.strip()
        self.assets = self.home / "downloaded"
        result = run("python3", str(ROOT / "scripts/release-artifacts.py"), "--source", revision,
                     "--output", str(self.assets), cwd=ROOT)
        self.assertEqual(result.returncode, 0, result.stderr)
        shutil.copyfile(self.bundle, self.assets / self.bundle.name)
        binary, _, sha, trust, cosign = self.linux_bundle(revision)
        binary.chmod(0o644)
        launch = ("python3", "scripts/signed-parity-input.py", "--bundle", str(self.assets), "--cosign", str(cosign),
                  "--sigstore-root", str(trust))
        result = run(*launch, cwd=checkout, env=os.environ | {'PARITY_TEST_ROTATE_ROOT': str(trust)})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(trust.read_text(), 'changed')
        trust.write_text('{}\n')
        executable, digest, output = json.loads(result.stdout.splitlines()[-1])
        self.assertEqual((executable, digest), (True, sha))
        self.assertEqual(Path(output).parent, Path("/work/artifacts"))
        retained = checkout / ".test-results/artifacts" / Path(output).name
        retained.mkdir(parents=True)
        replay = run(*launch, cwd=checkout)
        self.assertEqual(replay.returncode, 0, replay.stderr)
        self.assertNotEqual(json.loads(replay.stdout.splitlines()[-1])[-1], output)
        for invalid in ("/work/source/result", "/work/artifacts", "/work/artifacts/../elsewhere", output):
            rejected = run(*launch, "--output", invalid, cwd=checkout)
            self.assertEqual(rejected.returncode, 2, rejected.stderr)
            self.assertIn("already exists" if invalid == output else "inside /work/artifacts", rejected.stderr)
        self.assertEqual(binary.stat().st_mode & 0o777, 0o644)
        leftover = self.assets / 'git-locks-preview-aarch64-apple-darwin'
        leftover.write_text('from an earlier download')
        refused = run(*launch, cwd=checkout)
        self.assertEqual(refused.returncode, 1, refused.stderr)
        self.assertIn('absent from the signed manifest', refused.stderr)
        leftover.unlink()
        marker = self.home / 'verifier-called'
        # Scale the fixture's limit to one byte below its actual staged inputs.
        listing = run('git', 'ls-tree', '-rlz', revision, cwd=checkout)
        committed = sum(int(row.split('\t', 1)[0].split()[-1]) for row in listing.stdout.split('\0') if row)
        signed = runpy.run_path(str(checkout / 'scripts/signed-parity-input.py'))
        assets = sum((self.assets / name).stat().st_size for name in signed['ASSETS'] if (self.assets / name).is_file())
        limit = committed + assets + trust.stat().st_size + signed['LOG_LIMIT'] + signed['RECORD_LIMIT']

        def at_limit(amount):
            invoke = ("import runpy,sys; main=runpy.run_path('scripts/signed-parity-input.py')['main']; "
                      f"main.__globals__['SOURCE_LIMIT']={amount}; sys.exit(main())")
            return run('python3', '-c', invoke, *launch[2:], cwd=checkout,
                       env=os.environ | {'PARITY_TEST_VERIFY_MARKER': str(marker), 'PARITY_TEST_WORKER_LIMIT': str(amount)})

        admitted = at_limit(limit)
        self.assertEqual(admitted.returncode, 0, admitted.stderr)
        self.assertTrue(marker.is_file())
        marker.unlink()
        oversized = at_limit(limit - 1)
        self.assertEqual(oversized.returncode, 1, oversized.stderr)
        self.assertIn('64 MiB worker limit', oversized.stderr)
        self.assertFalse(marker.exists())
        for setting, diagnostic in (('LOG_LIMIT', 'verification log'), ('RECORD_LIMIT', 'verification record')):
            invoke = ("import runpy,sys; main=runpy.run_path('scripts/signed-parity-input.py')['main']; "
                      f"main.__globals__['{setting}']=1; sys.exit(main())")
            overflow = run('python3', '-c', invoke, *launch[2:], cwd=checkout)
            self.assertEqual(overflow.returncode, 1, overflow.stderr)
            self.assertIn(diagnostic + ' exceeds its reserved allowance', overflow.stderr)
        (checkout / "extra-fixture").write_text("untracked\n")
        result = run(*launch, cwd=checkout)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("requires a clean checkout", result.stderr)

        host_home = self.home / "host-home"
        host_home.mkdir()
        global_excludes = self.home / "global-excludes"
        global_excludes.write_text("extra-fixture\n")
        env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        env.update(HOME=str(host_home), XDG_CONFIG_HOME=str(host_home / ".config"))
        configured = run("git", "config", "--global", "core.excludesFile", str(global_excludes), cwd=checkout, env=env)
        self.assertEqual(configured.returncode, 0, configured.stderr)
        observed = run("git", "check-ignore", "--", "extra-fixture", cwd=checkout, env=env)
        self.assertEqual(observed.returncode, 0, observed.stderr)
        result = run(*launch, cwd=checkout, env=env)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("requires a clean checkout", result.stderr)

    def test_signed_driver_checks_destination_under_checkout_lock(self):
        import fcntl
        import sys
        from types import SimpleNamespace
        from unittest.mock import patch

        driver = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))['main']
        receipts = self.home / '.test-results'
        destination = receipts / 'artifacts/result'
        self.assertFalse(destination.exists())
        original_lock = fcntl.flock

        def finish_first_run(descriptor, operation):
            if Path(descriptor.name) == receipts / '.run.lock':
                destination.mkdir(parents=True)
                (destination / 'winner').write_text('first run')
            return original_lock(descriptor, operation)

        args = ['driver', '--signed-source', SOURCE, 'parity-signed.fixture', 'python3', 'scripts/linux-parity.py',
                '--output', '/work/artifacts/result']
        with (patch.dict(driver.__globals__, ROOT=self.home), patch.object(sys, 'argv', args),
              patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=2**45)),
              patch.object(tempfile, 'tempdir', str(self.home)), patch.object(fcntl, 'flock', finish_first_run),
              self.assertRaisesRegex(RuntimeError, 'destination already exists')):
            driver()
        self.assertFalse((receipts / 'result.json').exists())
        self.assertEqual([(p.name, p.read_text()) for p in destination.iterdir()], [('winner', 'first run')])

    def test_signed_driver_refuses_invalid_output_parents_before_start(self):
        import sys
        from types import SimpleNamespace
        from unittest.mock import patch

        driver = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))['main']
        receipts = self.home / '.test-results'
        previous = receipts / 'artifacts/previous'
        previous.mkdir(parents=True)
        (previous / 'matrix.json').write_text('previous evidence')
        (previous / 'alias').symlink_to(previous, target_is_directory=True)
        first = previous / 'first'
        first.mkdir()
        (first / 'matrix.json').write_bytes(b'first matrix')
        (first / 'receipt.json').write_text(json.dumps({'matrix.json': hashlib.sha256(b'first matrix').hexdigest()}))
        verify = runpy.run_path(str(ROOT / 'test/observation/verify-evidence.py'))['verify']
        self.assertEqual(verify(first, 'receipt.json', '.'), (1, []))
        for parent in ('matrix.json', 'alias', 'first', 'receipt.json'):
            args = ['driver', '--signed-source', SOURCE, 'stage', 'runner', '--output',
                    f'/work/artifacts/previous/{parent}/rerun']
            with (self.subTest(parent=parent), patch.dict(driver.__globals__, ROOT=self.home),
                  patch.object(sys, 'argv', args), patch.object(tempfile, 'tempdir', str(self.home)),
                  patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=2**45)),
                  self.assertRaisesRegex(RuntimeError, 'evidence destination parent')):
                driver()
            self.assertFalse((receipts / 'result.json').exists())
        self.assertEqual((previous / 'matrix.json').read_text(), 'previous evidence')
        self.assertFalse((previous / 'rerun').exists())
        self.assertEqual(verify(first, 'receipt.json', '.'), (1, []))

    def test_existing_receipt_named_directory_allows_a_sibling_destination(self):
        driver = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))
        receipts = self.home / '.test-results'
        legacy = receipts / 'artifacts/receipt.json'
        legacy.mkdir(parents=True)
        (legacy / 'receipt.json').write_text('{}')
        with driver['evidence_directory'](receipts, ('artifacts',)) as parent:
            self.assertEqual(os.fstat(parent).st_ino, legacy.parent.stat().st_ino)

    def test_signed_staging_accepts_exact_input_limit(self):
        parity = runpy.run_path(str(ROOT / 'scripts/signed-parity-input.py'))
        runner = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))
        self.assertEqual(parity['SOURCE_LIMIT'], runner['SOURCE_LIMIT'])
        first, second = self.home / 'one', self.home / 'two'
        first.write_bytes(b'ab')
        second.write_bytes(b'cde')
        files = [(first, self.home / 'copy1'), (second, self.home / 'copy2')]
        with self.assertRaisesRegex(ValueError, '64 MiB'):
            parity['stage_inputs'](files, 4)
        self.assertFalse(any(dest.exists() for _, dest in files))
        parity['stage_inputs'](files, 5)
        self.assertEqual([dest.read_bytes() for _, dest in files], [b'ab', b'cde'])

    def test_worker_evidence_stays_within_host_artifact_directory(self):
        import io
        import tarfile

        runner = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))
        retain = runner['retain_evidence']
        receipts = self.home / 'receipts'
        artifacts = receipts / 'artifacts'
        artifacts.mkdir(parents=True)
        other = self.home / 'other'
        other.mkdir()
        (artifacts / 'linked').symlink_to(other, target_is_directory=True)

        def export(directory, used=0):
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode='w') as archive:
                member = tarfile.TarInfo(f'artifacts/{directory}/fresh/result.txt')
                member.size = 2
                archive.addfile(member, io.BytesIO(b'ok'))
            stream.seek(0)
            with tarfile.open(fileobj=stream, mode='r|') as archive:
                retain(receipts, archive, used)

        with self.assertRaises(OSError):
            export('linked')
        self.assertEqual(list(other.iterdir()), [])
        first = artifacts / 'parity-worker'
        first.mkdir()
        (first / 'matrix.json').write_bytes(b'first matrix')
        (first / 'receipt.json').write_text(json.dumps({'matrix.json': hashlib.sha256(b'first matrix').hexdigest()}))
        verify = runpy.run_path(str(ROOT / 'test/observation/verify-evidence.py'))['verify']
        self.assertEqual(verify(first, 'receipt.json', '.'), (1, []))
        with self.assertRaisesRegex(RuntimeError, 'retained receipt'):
            export('parity-worker/run-ordinary')
        # Model a case-insensitive lookup on the Linux worker. The descriptor
        # returned below names the actual retained directory.
        from unittest.mock import patch
        open_path = os.open

        def open_alias(name, *args, **kwargs):
            return open_path('parity-worker' if name == 'PARITY-WORKER' else name, *args, **kwargs)

        with patch.object(os, 'open', open_alias), self.assertRaisesRegex(RuntimeError, 'retained receipt'):
            export('PARITY-WORKER/ordinary')
        self.assertEqual(verify(first, 'receipt.json', '.'), (1, []))
        export('plain')
        self.assertEqual((artifacts / 'plain/fresh/result.txt').read_bytes(), b'ok')
        with self.assertRaises(FileExistsError):
            export('plain')
        limit = runner['ARTIFACT_LIMIT']
        with self.assertRaisesRegex(RuntimeError, '80 MiB'):
            export('insufficient', limit - 2 * 4096)
        self.assertFalse((artifacts / 'insufficient/fresh').exists())
        export('exact', limit - 3 * 4096)
        self.assertEqual((artifacts / 'exact/fresh/result.txt').read_bytes(), b'ok')
        (artifacts / 'present/fresh').mkdir(parents=True)
        export('present', limit - 4096)
        self.assertEqual((artifacts / 'present/fresh/result.txt').read_bytes(), b'ok')

    def test_signed_export_publishes_after_tar_success_and_retries(self):
        import io
        import tarfile
        from unittest.mock import Mock, patch

        driver = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))
        receipts = self.home / 'receipts'
        previous = receipts / 'artifacts/previous'
        previous.mkdir(parents=True)
        marker = previous / 'receipt.json'
        marker.write_bytes(b'{}')
        destination = receipts / 'artifacts/group/run'
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode='w') as tar:
            manifest = json.dumps({'matrix.json': hashlib.sha256(b'{}').hexdigest()}).encode()
            for name, data in [('receipt.json', manifest), ('matrix.json', b'{}')]:
                member = tarfile.TarInfo('artifacts/group/run/' + name)
                member.size = len(data)
                tar.addfile(member, io.BytesIO(data))
        verify = runpy.run_path(str(ROOT / 'test/observation/verify-evidence.py'))['verify']
        finish = driver['finish_export']
        for failure in ('budget', 'tar', None):
            process = Mock(stdout=io.BytesIO(archive.getvalue()))
            process.wait.return_value = 1 if failure == 'tar' else 0
            limit = driver['retained_usage'](receipts) + 3 * 4096 if failure == 'budget' else 2**30
            with (self.subTest(failure=failure), patch.object(subprocess, 'Popen', return_value=process),
                  patch.dict(finish.__globals__, ARTIFACT_LIMIT=limit)):
                if failure:
                    with self.assertRaisesRegex(RuntimeError, '80 MiB|could not export'):
                        finish(receipts, 'worker', destination, 0, False)
                    self.assertEqual(json.loads((receipts / 'result.json').read_text())['state'], 'export_failed')
                    self.assertFalse(destination.exists())
                    self.assertEqual(list(destination.parent.iterdir()), [])
                else:
                    finish(receipts, 'worker', destination, 0, False)
                    self.assertEqual(verify(destination, 'receipt.json', '.'), (1, []))
                self.assertEqual(json.loads((receipts / 'result.json').read_text())['exit_code'], 2 if failure else 0)
                self.assertEqual(marker.read_bytes(), b'{}')

    def test_verifier_rejection_leaves_signed_destination_available(self):
        import io
        import tarfile
        from unittest.mock import Mock, patch

        receipt = runpy.run_path(str(ROOT / 'scripts/linux-parity.py'))['receipt']
        finish = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))['finish_export']
        verify = runpy.run_path(str(ROOT / 'test/observation/verify-evidence.py'))['verify']
        receipts = self.home / 'receipts'
        receipts.mkdir()
        destination = receipts / 'artifacts/run'
        for attempt in ('rejected', 'retry'):
            worker = self.home / attempt
            worker.mkdir()
            report = worker / 'matrix.json'
            report.write_text('{}')
            def prepare(worker=worker, report=report):
                receipt(worker, SOURCE, {'python': '3'}, [], report, self.assets, None, 'rust')
            if attempt == 'rejected':
                (worker / 'unlisted.txt').write_text('not inventoried')
                with self.assertRaises(subprocess.CalledProcessError):
                    prepare()
                self.assertFalse((worker / 'receipt.json').exists())
            else:
                prepare()
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode='w') as archive:
                archive.add(worker, arcname='artifacts/run')
            stream.seek(0)
            process = Mock(stdout=stream)
            process.wait.return_value = 0
            with patch.object(subprocess, 'Popen', return_value=process):
                if attempt == 'rejected':
                    with self.assertRaisesRegex(RuntimeError, 'did not produce a receipt'):
                        finish(receipts, 'worker', destination, 1, False)
                    self.assertFalse(destination.exists())
                else:
                    finish(receipts, 'worker', destination, 0, False)
            self.assertEqual(json.loads((receipts / 'result.json').read_text())['exit_code'],
                             2 if attempt == 'rejected' else 0)
        self.assertEqual(verify(destination, 'receipt.json', '.')[1], [])

    def test_arm_worker_retains_signed_identity_on_refusal(self):
        import io
        import sys
        import tarfile
        from unittest.mock import Mock, patch

        finish = runpy.run_path(str(ROOT / 'scripts/docker-run.py'))['finish_export']
        verify = runpy.run_path(str(ROOT / 'test/observation/verify-evidence.py'))['verify']
        _, _, sha, trust, cosign = self.linux_bundle()
        log = self.assets / 'verification.txt'
        _, identity = runpy.run_path(str(ROOT / 'scripts/signed-parity-input.py'))['verify_signed_linux'](
            self.assets, SOURCE, cosign, trust, log)
        shutil.copyfile(trust, self.assets / 'trusted_root.json')
        record = self.assets / 'verification.json'
        record.write_text(json.dumps(identity))
        # Use the real artifacts directory: /work/artifacts is a symlink and the
        # fd-checked verifier refuses directory symlinks in the path (#267).
        with tempfile.TemporaryDirectory(dir='/evidence/artifacts') as temp:
            output = Path(temp) / 'run'
            argv = ['parity', '--signed-bundle', str(self.assets), '--signed-verification-sha256',
                    hashlib.sha256(record.read_bytes()).hexdigest(), '--revision', SOURCE,
                    '--git-profile', 'worker', '--output', str(output)]
            arm_worker = """
import platform, runpy, sys
from unittest.mock import Mock, patch
main = runpy.run_path('scripts/linux-parity.py')['main']
with (patch.object(platform, 'machine', return_value='aarch64'),
      patch.dict(main.__globals__, preview_startup=Mock(side_effect=AssertionError('candidate started')),
                 run_cell=Mock(side_effect=AssertionError('fixture started')))):
    sys.exit(main())
"""
            process_result = run(sys.executable, '-c', arm_worker, *argv[1:], cwd=ROOT)
            self.assertEqual(process_result.returncode, 1)
            self.assertIn('requires a Linux x86-64 worker', process_result.stderr)
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode='w') as tar:
                tar.add(output, arcname='artifacts/run')
            archive_bytes = stream.getvalue()
            stream.seek(0)
            process = Mock(stdout=stream)
            process.wait.return_value = 0
            receipts = self.home / 'receipts'
            receipts.mkdir()
            destination = receipts / 'artifacts/run'
            pinned = hashlib.sha256(record.read_bytes()).hexdigest()
            with patch.object(subprocess, 'Popen', return_value=process):
                with self.assertRaisesRegex(RuntimeError, 'verification record differs'):
                    finish(receipts, 'worker', destination, process_result.returncode, False, '0' * 64)
                self.assertFalse(destination.exists())
                manifest = output / 'receipt.json'
                original = manifest.read_bytes()
                for defect in ('missing command', 'empty directory'):
                    with self.subTest(defect=defect):
                        if defect == 'missing command':
                            incomplete_receipt = json.loads(original)
                            del incomplete_receipt['command']
                            manifest.write_text(json.dumps(incomplete_receipt))
                        else:
                            (output / 'empty').mkdir()
                        altered = io.BytesIO()
                        with tarfile.open(fileobj=altered, mode='w') as tar:
                            tar.add(output, arcname='artifacts/run')
                        altered.seek(0)
                        process.stdout = altered
                        with self.assertRaisesRegex(RuntimeError, 'receipt inventory differs'):
                            finish(receipts, 'worker', destination, process_result.returncode, False, pinned)
                        self.assertFalse(destination.exists())
                        manifest.write_bytes(original)
                        if defect == 'empty directory':
                            (output / 'empty').rmdir()
                omitted = next(iter(json.loads((output / 'receipt.json').read_bytes())['scripts']))
                incomplete = io.BytesIO()
                with tarfile.open(fileobj=incomplete, mode='w') as tar:
                    tar.add(output, arcname='artifacts/run', filter=lambda entry:
                            None if entry.name == 'artifacts/run/' + omitted else entry)
                incomplete.seek(0)
                process.stdout = incomplete
                with self.assertRaisesRegex(RuntimeError, 'receipt inventory differs'):
                    finish(receipts, 'worker', destination, process_result.returncode, False, pinned)
                self.assertFalse(destination.exists())
                standalone = json.loads((output / 'signed/identity.json').read_bytes())
                standalone['sha256'] = '0' * 64
                altered_matrix = json.loads((output / 'matrix.json').read_bytes())
                altered_matrix['rust_only']['cli_fixtures'] = [
                    {'implementation': 'rust-only', 'fixture': 'test/input-contract.py',
                     'source_commit': SOURCE, 'executable_sha256': '0' * 64, 'outcome': 'unrun'}]
                for filename, changed_bytes, error in (
                        ('signed/verification.txt', b'changed after verification', 'verification.txt differs'),
                        ('signed/identity.json', json.dumps(standalone).encode(), 'candidate identity differs'),
                        ('matrix.json', json.dumps(altered_matrix).encode(), 'renewal fixture identity differs')):
                    path = output / filename
                    original = path.read_bytes()
                    manifest = output / 'receipt.json'
                    original_manifest = manifest.read_bytes()
                    changed_receipt = json.loads(original_manifest)
                    changed_receipt['artifacts'][filename] = hashlib.sha256(changed_bytes).hexdigest()
                    path.write_bytes(changed_bytes)
                    manifest.write_text(json.dumps(changed_receipt))
                    self.assertEqual(verify(output, 'receipt.json', '.')[1], [])
                    changed = io.BytesIO()
                    with tarfile.open(fileobj=changed, mode='w') as tar:
                        tar.add(output, arcname='artifacts/run')
                    changed.seek(0)
                    process.stdout = changed
                    with self.assertRaisesRegex(RuntimeError, error):
                        finish(receipts, 'worker', destination, process_result.returncode, False, pinned)
                    self.assertFalse(destination.exists())
                    path.write_bytes(original)
                    manifest.write_bytes(original_manifest)
                manifest = output / 'receipt.json'
                changed_receipt = json.loads(manifest.read_text())
                changed_receipt['source']['revision'] = '0' * 40
                manifest.write_text(json.dumps(changed_receipt))
                changed = io.BytesIO()
                with tarfile.open(fileobj=changed, mode='w') as tar:
                    tar.add(output, arcname='artifacts/run')
                changed.seek(0)
                process.stdout = changed
                with self.assertRaisesRegex(RuntimeError, 'receipt revision differs'):
                    finish(receipts, 'worker', destination, process_result.returncode, False, pinned)
                self.assertFalse(destination.exists())
                process.stdout = io.BytesIO(archive_bytes)
                finish(receipts, 'worker', destination, process_result.returncode, False, pinned)
            self.assertEqual(json.loads((receipts / 'result.json').read_text())['exit_code'], 1)
            self.assertEqual(verify(destination, 'receipt.json', '.')[1], [])
            self.assertEqual(json.loads((destination / 'signed/identity.json').read_text())['sha256'], sha)
            report = json.loads((destination / 'matrix.json').read_text())
            self.assertEqual(report['rust_startup']['outcome'], 'unrun')
            self.assertIn('aarch64', report['rust_startup']['reason'])
            self.assertTrue(all(row['outcome'] == 'unrun' for row in report['cells']))

    def test_linux_parity_selects_only_the_verified_executable(self):
        parity = runpy.run_path(str(ROOT / "scripts/signed-parity-input.py"))
        verify = parity['verify_signed_linux']
        guarded = parity['verify_guarded_linux']
        target = RUST_TARGETS[0]
        binary, linux, sha, trust, cosign = self.linux_bundle()
        log = self.home / 'verification.log'

        selected, metadata = verify(self.assets, SOURCE, cosign, trust, log)
        self.assertEqual(selected, binary)
        self.assertEqual(selected.read_bytes(), linux)
        self.assertEqual((metadata['source_commit'], metadata['target'], metadata['sha256']), (SOURCE, target, sha))
        self.assertEqual(metadata['signature']['workflow'], IDENTITY)
        self.assertTrue(log.is_file())
        evidence = self.home / 'guarded'
        evidence.mkdir()
        shutil.copyfile(log, self.assets / 'verification.txt')
        shutil.copyfile(trust, self.assets / 'trusted_root.json')
        record = self.assets / 'verification.json'
        record.write_text(json.dumps(metadata))
        pinned = hashlib.sha256(record.read_bytes()).hexdigest()
        self.assertEqual(guarded(self.assets, SOURCE, pinned, evidence), (binary, metadata))
        record.write_text(record.read_text() + '\n')
        with self.assertRaisesRegex(ValueError, 'differs from the guarded invocation'):
            guarded(self.assets, SOURCE, pinned, evidence)
        record.write_text(json.dumps(metadata))

        with self.assertRaisesRegex(ValueError, 'source commit mismatch'):
            verify(self.assets, '0' * 40, cosign, trust, log)
        binary.chmod(0o600)
        with self.assertRaisesRegex(ValueError, 'executable'):
            guarded(self.assets, SOURCE, pinned, evidence)
        binary.chmod(0o755)
        binary.write_bytes(linux + b'changed')
        with self.assertRaisesRegex(ValueError, 'release verification failed'):
            verify(self.assets, SOURCE, cosign, trust, log)
        with self.assertRaisesRegex(ValueError, 'guarded release checksum verification failed'):
            guarded(self.assets, SOURCE, pinned, evidence)
        binary.write_bytes(linux)
        self.bundle.write_text(json.dumps({'identity': 'wrong', 'issuer': ISSUER}))
        with self.assertRaisesRegex(ValueError, 'release verification failed'):
            verify(self.assets, SOURCE, cosign, trust, log)
        self.bundle.write_text(json.dumps({'identity': IDENTITY, 'issuer': ISSUER}))
        binary.unlink()
        with self.assertRaisesRegex(ValueError, 'release verification failed'):
            verify(self.assets, SOURCE, cosign, trust, log)
        self.rust_inventory([RUST_TARGETS[1]])
        with self.assertRaisesRegex(ValueError, 'signed Linux target is missing'):
            verify(self.assets, SOURCE, cosign, trust, log)

    def test_bash_only_asset_update_keeps_both_rust_candidates_verifiable(self):
        manifest = self.rust_inventory(RUST_TARGETS)
        sums = self.assets / "SHA256SUMS"
        original_sums = sums.read_text().splitlines(keepends=True)
        bash = self.assets / "git-locks"
        bash.write_bytes(bash.read_bytes() + b"\n# Bash-only fixture update\n")
        stale = self.verify()
        self.assertNotEqual(stale.returncode, 0)
        self.assertIn("release checksum mismatch", stale.stderr)
        sums.write_text(f"{hashlib.sha256(bash.read_bytes()).hexdigest()}  git-locks\n"
                        + "".join(original_sums[1:]))
        for entry in manifest["rust_candidates"]:
            candidate = self.assets / entry["filename"]
            digest = hashlib.sha256(candidate.read_bytes()).hexdigest()
            self.assertIn(f"{digest}  {candidate.name}\n", original_sums)
        result = self.verify()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_verifier_refuses_unsupported_rust_platform(self):
        target = "x86_64-pc-windows-msvc"
        self.rust_inventory([target])
        rejected = self.verify()
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn(f"unsupported Rust candidate platform: {target}", rejected.stderr)

        manifest = self.rust_inventory(RUST_TARGETS[:1])
        name = f"git-locks-preview-{target}"
        candidate = manifest["rust_candidates"][0]
        (self.assets / candidate["filename"]).rename(self.assets / name)
        candidate["filename"] = name
        (self.assets / "release-manifest.json").write_text(json.dumps(manifest) + "\n")
        (self.assets / "SHA256SUMS").write_text("".join(
            f"{hashlib.sha256((self.assets / entry).read_bytes()).hexdigest()}  {entry}\n"
            for entry in (*ASSETS, name)
        ))
        rejected = self.verify()
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn(f"unsupported Rust candidate filename: {name}", rejected.stderr)

    def test_manifest_is_checked_before_using_its_rust_inventory(self):
        manifest = self.rust_inventory(RUST_TARGETS)
        manifest["rust_candidates"][0]["target"] = "x86_64-pc-windows-msvc"
        (self.assets / "release-manifest.json").write_text(json.dumps(manifest) + "\n")
        rejected = self.verify()
        self.assertNotEqual(rejected.returncode, 0)
        self.assertIn("release manifest checksum mismatch", rejected.stderr)

    def test_artifact_assembly_includes_each_requested_candidate_in_signed_inventory(self):
        fixture = self.rust_inventory(RUST_TARGETS)
        directories = []
        for entry in reversed(fixture["rust_candidates"]):
            directory = self.home / entry["target"]
            directory.mkdir()
            (directory / "candidate.json").write_text(json.dumps(entry))
            shutil.copyfile(self.assets / entry["filename"], directory / "git-locks-preview")
            directories.append(directory)
        output = self.home / "assembled"
        flags = [arg for directory in directories for arg in ("--rust-candidate", str(directory))]
        prepared = run("python3", str(ROOT / "scripts/release-artifacts.py"), "--source", SOURCE,
                       "--output", str(output), *flags)
        self.assertEqual(prepared.returncode, 0, prepared.stderr)
        self.assertEqual(json.loads((output / "release-manifest.json").read_text()), fixture)
        for entry in fixture["rust_candidates"]:
            artifact = output / entry["filename"]
            self.assertTrue(os.access(artifact, os.X_OK))
            self.assertEqual(artifact.read_bytes(), (self.assets / artifact.name).read_bytes())
        shutil.copyfile(self.bundle, output / self.bundle.name)
        verified = run("sh", "-c", verify_block(), "verify-git-locks.sh", IDENTITY, cwd=output, env=self.env)
        self.assertEqual(verified.returncode, 0, verified.stderr)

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
    def test_staging_refuses_a_candidate_with_a_missing_command(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "preview"
            binary.write_text(
                "#!/usr/bin/env python3\n"
                "import json, os, sys\n"
                "command = sys.argv[1]\n"
                "if command == os.environ.get('MISSING_COMMAND'):\n"
                "    sys.exit(2)\n"
                "print(json.dumps({'event': 'usage', 'usage': f'usage: git locks {command}'}))\n"
            )
            binary.chmod(0o755)
            output = root / "stage"
            command = ("python3", str(ROOT / "scripts/stage-rust-candidate.py"),
                       "--target", RUST_TARGETS[0], "--source", SOURCE,
                       "--rustc-version", "rustc 1.96.0 (4c9b5df 2026-05-25)",
                       "--binary", str(binary), "--output", str(output))
            missing = run(*command, env=os.environ | {"MISSING_COMMAND": "recover"})
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn("incomplete command set: recover", missing.stderr)
            self.assertFalse(output.exists())
            ready = run(*command)
            self.assertEqual(ready.returncode, 0, ready.stderr)
            self.assertTrue(os.access(output / "git-locks-preview", os.X_OK))
            record = json.loads((output / "candidate.json").read_text())
            self.assertEqual(record["source_commit"], SOURCE)
            self.assertEqual(record["target"], RUST_TARGETS[0])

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
            root = Path(directory)
            (root / "CHANGELOG.md").write_text(changelog)
            scripts = root / "scripts"
            scripts.mkdir()
            # Exercise changelog extraction after a successful release probe.
            # test/release-intent.py exercises the real probe with mocked Git and GitHub.
            (scripts / "release-intent.sh").write_text(
                '[[ $# -eq 2 && $1 == release-is-absent && $2 == "v$RELEASE_VERSION" ]] || exit 2\n'
                'echo "mock release probe checked $2" >&2\n'
            )
            for version in ("0.10.0", "0.10.1"):
                with self.subTest(version=version):
                    result = run(
                        "bash", "-c", preflight + '\nprintf "%s\\n" "$notes"\n',
                        cwd=directory,
                        env=os.environ | {
                            "RELEASE_VERSION": version, "RELEASE_TAG": f"v{version}", "RUNNER_TEMP": directory,
                        },
                    )
                    self.assertIn(f"mock release probe checked v{version}", result.stderr)
                    if version == "0.10.0":
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertEqual(result.stdout, "Requested release\n")
                    else:
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn("CHANGELOG.md has no section for 0.10.1", result.stdout)

    def test_guard_dispatch_stages_only_from_main_and_cannot_publish_bash(self):
        workflow = yaml.load((ROOT / ".github/workflows/ci.yml").read_text(), Loader=yaml.BaseLoader)
        self.assertEqual(workflow["on"]["push"], {"branches": ["main"]})
        self.assertEqual(
            workflow["concurrency"]["group"],
            "ci-${{ github.event_name }}-${{ github.event_name == 'workflow_dispatch' && github.run_id || "
            "github.event.pull_request.number || github.sha }}",
        )
        self.assertEqual(workflow["concurrency"]["cancel-in-progress"], "${{ github.event_name == 'pull_request' }}")
        self.assertIn("workflow_dispatch", workflow["on"])
        self.assertEqual(workflow["on"]["workflow_dispatch"]["inputs"]["guard-version"]["required"], "false")
        release = workflow["jobs"]["release"]
        self.assertEqual(
            release["if"],
            "github.ref == 'refs/heads/main' && "
            "(github.event_name == 'push' || (github.event_name == 'workflow_dispatch' && inputs.guard-version != ''))",
        )
        steps = release["steps"]
        push = "github.event_name == 'push'"
        dispatch = "github.event_name == 'workflow_dispatch'"
        steps_by_name = {step.get("name"): step for step in steps}
        self.assertEqual(steps[0]["with"]["persist-credentials"], "${{ github.event_name == 'push' }}")
        handoff, = (step for step in steps if step.get("id") == "release_version")
        self.assertEqual(handoff["if"], push)
        for name in ("Prepare and sign release assets", "Tag and publish the signed release"):
            self.assertTrue(steps_by_name[name]["if"].startswith(push))
        guard = steps_by_name["Stage signed PublicationGuard candidate"]
        upload = steps_by_name["Upload staged PublicationGuard files"]
        for step in (steps_by_name["Validate PublicationGuard stage input"], guard, upload):
            self.assertEqual(step["if"], dispatch)
        self.assertLess(steps.index(guard), steps.index(upload))
        self.assertIn('scripts/stage-publication-guard.py --source "$GITHUB_SHA" --version "$GUARD_VERSION"', guard["run"])
        self.assertEqual(guard["env"]["GUARD_VERSION"], "${{ inputs.guard-version }}")
        self.assertNotIn("--identity", guard["run"])
        self.assertNotIn("gh release", guard["run"])
        self.assertNotIn("git tag", guard["run"])
        self.assertNotIn("git push", guard["run"])
        self.assertEqual(upload["with"]["retention-days"], "7")
        self.assertEqual(upload["with"]["if-no-files-found"], "error")
        self.assertEqual(
            [path.rsplit("/", 1)[1] for path in upload["with"]["path"].splitlines()],
            [
                "publication-guard-source.tar.gz", "publication-guard-manifest.json",
                "publication-guard-SHA256SUMS", "publication-guard-SHA256SUMS.sigstore.json",
            ],
        )
        preflight = steps_by_name["Validate PublicationGuard stage input"]["run"]
        for version, accepted in (("0.1.0", True), ("0.1", False), ("0.1.0-rc1", False),
                                  ("0.1.0\n2.0.0", False), ("$(touch untrusted)", False)):
            with self.subTest(version=version):
                result = run(
                    "bash", "-c", preflight, cwd=ROOT,
                    env=os.environ | {
                        "GUARD_VERSION": version,
                        "GITHUB_SHA": run("git", "rev-parse", "HEAD", cwd=ROOT).stdout.strip(),
                    },
                )
                self.assertEqual(result.returncode == 0, accepted, result.stdout + result.stderr)

    def test_signs_and_verifies_before_publication_with_release_only_oidc(self):
        workflow = yaml.load((ROOT / ".github/workflows/ci.yml").read_text(), Loader=yaml.BaseLoader)
        enabled = [
            name for name, job in workflow["jobs"].items()
            if job.get("permissions", {}).get("id-token") == "write"
        ]
        self.assertEqual(enabled, ["rust-candidate-release", "release"])
        self.assertNotEqual(workflow.get("permissions", {}).get("id-token"), "write")
        release = workflow["jobs"]["release"]
        self.assertEqual(
            release["if"],
            "github.ref == 'refs/heads/main' && "
            "(github.event_name == 'push' || (github.event_name == 'workflow_dispatch' && inputs.guard-version != ''))",
        )
        steps = release["steps"]
        sign, = (index for index, step in enumerate(steps) if "cosign sign-blob" in step.get("run", ""))
        publish, = (index for index, step in enumerate(steps) if "gh release create" in step.get("run", ""))
        self.assertLess(sign, publish)
        self.assertIn("cosign verify-blob", steps[sign]["run"])
        self.assertIn(IDENTITY, steps[sign]["run"])
        self.assertIn(ISSUER, steps[sign]["run"])
        self.assertIn('SHA256SUMS.sigstore.json', steps[publish]["run"])

    def test_rust_candidate_signing_is_main_dispatch_only_and_never_publishes(self):
        workflow = yaml.load((ROOT / ".github/workflows/ci.yml").read_text(), Loader=yaml.BaseLoader)
        builders = workflow["jobs"]["rust-candidates"]
        targets = [cell["target"] for cell in builders["strategy"]["matrix"]["include"]]
        self.assertEqual(targets, list(RUST_TARGETS))
        self.assertNotEqual(builders.get("permissions", {}).get("id-token"), "write")
        build, = (step["run"] for step in builders["steps"] if "scripts/stage-rust-candidate.py" in step.get("run", ""))
        self.assertIn('test "$(rustc -vV | sed -n \'s/^host: //p\')" = "$TARGET"', build)
        self.assertIn('cargo build --release --locked --bin git-locks-preview --target "$TARGET"', build)
        stage = workflow["jobs"]["rust-candidate-release"]
        self.assertEqual(stage["if"], "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && inputs.rust-candidate")
        self.assertEqual(stage["needs"], ["rust-candidates", "lint-and-test", "rust-core"])
        self.assertEqual(stage["permissions"], {"contents": "read", "id-token": "write"})
        commands = "\n".join(step.get("run", "") for step in stage["steps"])
        self.assertIn(IDENTITY, commands)
        self.assertIn("cosign sign-blob", commands)
        self.assertIn("verify-git-locks.sh", commands)
        self.assertNotRegex(commands, r"\b(?:gh release|git tag|git push)\b")
        extract, = re.findall(r"(awk '/\^<!-- begin release verification.*?verify-git-locks\.sh\")", commands, re.DOTALL)
        with tempfile.TemporaryDirectory() as directory:
            result = run("sh", "-c", extract, cwd=ROOT, env=os.environ | {"RUNNER_TEMP": directory})
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((Path(directory) / "verify-git-locks.sh").read_text(), verify_block())


if __name__ == "__main__":
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    unittest.main()
