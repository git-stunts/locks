"""Run README verification in a fresh consumer container."""

from pathlib import Path
import shutil
import subprocess
import tempfile

PRODUCTION = (
    "https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main"
)
PROOF = (
    "https://github.com/git-stunts/locks/.github/workflows/ci.yml"
    "@refs/heads/proof/86-release-signing"
)
document = Path("README.md").read_text()
block = document.split("<!-- begin release verification -->\n```sh\n", 1)[1].split(
    "```\n<!-- end release verification -->", 1
)[0]
assert block.count(PRODUCTION) == 1
proof_block = block.replace(PRODUCTION, PROOF, 1)


def run(working_dir, name, script=proof_block, want=None):
    result = subprocess.run(
        ["sh", "-c", script], cwd=working_dir, text=True, capture_output=True, check=False,
    )
    if want is None:
        assert result.returncode == 0, result.stdout + result.stderr
        print(result.stdout, end="")
    else:
        assert result.returncode != 0 and want in result.stderr, result.stdout + result.stderr
    print("PASS", name, flush=True)


with tempfile.TemporaryDirectory() as directory:
    consumer = Path(directory) / "fresh consumer"
    shutil.copytree("valid", consumer)
    run(consumer, "real OIDC signature and README checksum verification")
    run(consumer, "production identity rejects proof signature", block, want="subject")
    for name in ("git-locks", "git-locks.schema.json"):
        target = consumer / name
        before = target.read_bytes()
        target.write_bytes(before + b"x")
        run(consumer, f"modified {name}", want="checksum")
        target.write_bytes(before)
    bundle = consumer / "SHA256SUMS.sigstore.json"
    bundle.unlink()
    run(consumer, "missing signature", want="SHA256SUMS.sigstore.json")
    incorrect = Path(directory) / "authentic but inconsistent manifest"
    shutil.copytree("source-mismatch", incorrect)
    run(incorrect, "signed source mismatch", want="release source commit mismatch")
