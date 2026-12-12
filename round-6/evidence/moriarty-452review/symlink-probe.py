"""Probe retained-evidence reads against symlink manifests, directory aliases, and related refusals."""
import hashlib
import json
import os
import runpy
import stat
import tempfile
from pathlib import Path

integrity = runpy.run_path("scripts/evidence_integrity.py")
verify = integrity["verify"]
read_regular = integrity["read_regular"]

def digest(data):
    return hashlib.sha256(data).hexdigest()

results = {}
with tempfile.TemporaryDirectory(prefix="bs-evidence-") as tmp:
    tree = Path(tmp).resolve()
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
    other = target / "other"
    other.write_bytes(payload)
    listed.symlink_to("other")
    results["listed_symlink"] = verify(tree, "sha256.json", "data")
    listed.unlink()
    listed.write_bytes(payload)

    nested = target / "nested"
    nested.mkdir()
    nested_payload = b"nested fixture\n"
    (nested / "item").write_bytes(nested_payload)
    (tree / "sha256.json").write_text(json.dumps({
        "schema": digest(payload),
        "nested/item": digest(nested_payload),
    }))
    results["nested_regular"] = verify(tree, "sha256.json", "data")

    nested_alias = target / "nested-alias"
    nested_alias.symlink_to("nested", target_is_directory=True)
    (tree / "sha256.json").write_text(json.dumps({
        "schema": digest(payload),
        "nested-alias/item": digest(nested_payload),
    }))
    results["nested_directory_alias"] = verify(tree, "sha256.json", "data")
    nested_alias.unlink()

    (tree / "sha256.json").write_text(json.dumps({"schema": digest(payload)}))
    fifo = target / "schema"
    fifo.unlink()
    os.mkfifo(fifo)
    results["listed_fifo"] = verify(tree, "sha256.json", "data")
    fifo.unlink()
    fifo.write_bytes(payload)

    as_dir = target / "schema"
    as_dir.unlink()
    as_dir.mkdir()
    results["listed_directory"] = verify(tree, "sha256.json", "data")
    as_dir.rmdir()
    as_dir.write_bytes(payload)

    results["read_regular_bytes"] = read_regular(tree / "sha256.json") == (tree / "sha256.json").read_bytes()
    try:
        read_regular(alias)
        results["read_regular_symlink"] = "accepted"
    except Exception as error:
        results["read_regular_symlink"] = type(error).__name__

print(json.dumps({
    k: ({"count": v[0], "failures": v[1]} if isinstance(v, tuple) else v)
    for k, v in results.items()
}, indent=2))
print("integrity_has_read_regular", "read_regular" in integrity)
print("integrity_has_NotRegularFile", "NotRegularFile" in integrity)
