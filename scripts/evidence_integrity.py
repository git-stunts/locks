"""Validate the integrity of retained evidence files and receipts."""

import hashlib
import json
import os
import re
import stat
from pathlib import Path, PurePosixPath

import jsonschema

ROOT = Path(__file__).resolve().parents[1]
RECEIPT_SCHEMA = "git-locks-evidence-receipt/1"
HISTORICAL_EVIDENCE = "docs/studies/hierarchical-intentions/evidence"
HISTORICAL_MANIFEST = f"{HISTORICAL_EVIDENCE}/source-manifest.json"
HISTORICAL_SOURCE = f"{HISTORICAL_EVIDENCE}/source"
HISTORICAL_FILES = ("check.py", "prototype.py")
DIGEST = re.compile(r"[0-9a-f]{40}|[0-9a-f]{64}")


def inside(name):
    """A manifest key that names a path inside its directory: relative, normalized, no '.' or '..' parts."""
    if not isinstance(name, str) or not name or "\\" in name or "\0" in name:
        return False
    parts = name.split("/")
    return not PurePosixPath(name).is_absolute() and all(part not in ("", ".", "..") for part in parts)


def listed_paths(manifest, document, prefix, failures):
    """The path-to-digest map a manifest binds, or None when the manifest itself is invalid."""
    if isinstance(document, dict) and document.get("schema") == RECEIPT_SCHEMA:
        schema = json.loads((ROOT / "schema/evidence-receipt.schema.json").read_text())
        errors = sorted(jsonschema.Draft202012Validator(schema).iter_errors(document), key=lambda e: list(e.absolute_path))
        if errors:
            for error in errors:
                where = "/".join(str(part) for part in error.absolute_path) or "(receipt)"
                failures.append(f"{manifest}: receipt invalid at {where}: {error.message}")
            return None
        source = document["source"]
        groups = [source.get("archive", {}), source.get("files", {}), document["scripts"], document["artifacts"]]
    elif isinstance(document, dict):
        groups = [document]
    else:
        failures.append(f"{manifest}: manifest is not a JSON object")
        return None
    paths = {}
    for group in groups:
        for name, digest in group.items():
            if not inside(name):
                failures.append(f"{manifest}: path {name!r} is outside its directory or not normalized")
            elif not isinstance(digest, str) or not DIGEST.fullmatch(digest):
                failures.append(f"{manifest}: {prefix / name} has no SHA-1 or SHA-256 lowercase hex digest")
            elif paths.get(name, digest) != digest:
                failures.append(f"{manifest}: {prefix / name} is listed with two digests")
            else:
                paths[name] = digest
    return None if any(f.startswith(f"{manifest}: ") for f in failures) else paths


def verify(root, manifest, target):
    """Return (number of verified paths, failures) for one target."""
    failures = []
    manifest_path, target_path = root / manifest, root / target
    try:
        document = json.loads(manifest_path.read_bytes())
    except FileNotFoundError:
        return 0, [f"missing manifest: {manifest}"]
    except (OSError, ValueError) as error:
        return 0, [f"unreadable manifest: {manifest}: {error}"]
    if not os.path.lexists(target_path):
        return 0, [f"missing target: {target}"]
    single = not target_path.is_dir() or target_path.is_symlink()
    base, prefix = (target_path.parent, PurePosixPath(target).parent) if single else (target_path, PurePosixPath(target))
    if (PurePosixPath(manifest), PurePosixPath(target)) == (PurePosixPath(HISTORICAL_MANIFEST), PurePosixPath(HISTORICAL_SOURCE)):
        # The study predates shared receipts and names the scripts as they were run.
        tested_files = document.get("tested_files") if isinstance(document, dict) else None
        if not isinstance(tested_files, dict) or set(tested_files) != set(HISTORICAL_FILES):
            return 0, [f"{manifest}: tested_files must contain check.py and prototype.py"]
        document = {f"{name}.txt": digest for name, digest in tested_files.items()}
    paths = listed_paths(manifest, document, prefix, failures)
    if paths is None:
        return 0, failures
    if single and set(paths) != {target_path.name}:
        for name in sorted(set(paths) - {target_path.name}):
            failures.append(f"listed outside a single-file target: {prefix / name}")
        if target_path.name not in paths:
            failures.append(f"not listed: {target}")
        paths = {name: digest for name, digest in paths.items() if name == target_path.name}
    for name, expected in sorted(paths.items()):
        path = base / name
        try:
            mode = path.lstat().st_mode
        except (FileNotFoundError, NotADirectoryError):
            failures.append(f"missing: {prefix / name}")
            continue
        if not stat.S_ISREG(mode):
            failures.append(f"not a regular file: {prefix / name}")
            continue
        algorithm = hashlib.sha1 if len(expected) == 40 else hashlib.sha256
        try:
            digest = algorithm(path.read_bytes()).hexdigest()
        except OSError as error:
            failures.append(f"unreadable: {prefix / name}: {error.strerror}")
            continue
        if digest != expected:
            failures.append(f"checksum differs: {prefix / name}")
    if not single:
        def unlistable(error):
            # A directory the walk cannot read could hide unlisted files; fail closed.
            where = Path(error.filename).relative_to(base).as_posix() if error.filename else "."
            failures.append(f"cannot list: {prefix / where}")

        for directory, subdirectories, files in os.walk(base, onerror=unlistable):
            here = Path(directory)
            if here != base and not subdirectories and not files:
                where = here.relative_to(base).as_posix()
                failures.append(f"empty subdirectory: {prefix / where}")
            subdirectories.sort()
            for entry in sorted(files + [d for d in subdirectories if (here / d).is_symlink()]):
                relative = (here / entry).relative_to(base).as_posix()
                if relative not in paths and here / entry != manifest_path:
                    failures.append(f"not listed in {manifest}: {prefix / relative}")
    return len(paths), failures
