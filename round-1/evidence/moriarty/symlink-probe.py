"""Probe retained-evidence reads against symlink manifests and directory aliases."""
import hashlib
import json
import os
import runpy
import tempfile
from pathlib import Path

verify = runpy.run_path("scripts/evidence_integrity.py")["verify"]
cli = runpy.run_path("test/observation/verify-evidence.py")

def digest(data):
    return hashlib.sha256(data).hexdigest()

results = {}
with tempfile.TemporaryDirectory(prefix="bs-evidence-") as tmp:
    tree = Path(tmp)
    target = tree / "data"
    target.mkdir()
    payload = b"plain fixture\n"
    (target / "schema").write_bytes(payload)
    (tree / "sha256.json").write_text(json.dumps({"schema": digest(payload)}))

    results["regular"] = verify(tree, "sha256.json", "data")

    alias = tree / "alias.json"
    alias.symlink_to("sha256.json")
    results["symlink_manifest"] = verify(tree, "alias.json", "data")

    directory_alias = tree / "alias-dir"
    directory_alias.symlink_to("data", target_is_directory=True)
    results["directory_alias_file"] = verify(tree, "sha256.json", "alias-dir/schema")
    results["directory_alias_manifest"] = verify(tree, "alias-dir/schema", "data")

    listed = target / "schema"
    listed.unlink()
    listed.symlink_to(tree / "sha256.json")
    # restore a matching listed file via symlink to a same-bytes file
    listed.unlink()
    other = target / "other"
    other.write_bytes(payload)
    listed.symlink_to("other")
    results["listed_symlink"] = verify(tree, "sha256.json", "data")

print(json.dumps({k: {"count": v[0], "failures": v[1]} for k, v in results.items()}, indent=2))
print("verify_evidence_has_read_regular", hasattr(cli, "read_regular") or "read_regular" in cli)
print("integrity_has_read_regular", "read_regular" in runpy.run_path("scripts/evidence_integrity.py"))
