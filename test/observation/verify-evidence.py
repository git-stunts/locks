#!/usr/bin/env python3
"""Verify every retained-evidence directory against its manifest, reading the copied working tree.

Each target is a directory, or a single file, paired with a manifest. A manifest is either a flat JSON object
mapping paths relative to the target's directory to SHA-1 (40 hex) or SHA-256 (64 hex) digests, or an evidence
receipt (schema/evidence-receipt.schema.json) whose source archive or files, scripts and artifacts are such maps. A target
fails when a listed file is missing, is not a regular file or has other bytes, when a directory holds a regular
file, symbolic link or other entry its manifest does not list (the manifest itself excepted), or when a listed
path is not a normalized relative path inside the target, or when a subdirectory is empty or cannot be listed. Nothing is read from Git: the files on disk, which
include staged and uncommitted changes, are the evidence. Exit 0 when every target verifies, 1 otherwise.
"""

import subprocess as _guard_subprocess
from pathlib import Path as _GuardPath

_guard_subprocess.run(["node", str(_GuardPath(__file__).resolve().parents[2] / "scripts/require-docker.mjs")], check=True)

import argparse
import errno
import hashlib
import json
import os
import re
import stat
import sys
from pathlib import Path, PurePosixPath

import jsonschema

ROOT = Path(__file__).resolve().parents[2]
RECEIPT_SCHEMA = "git-locks-evidence-receipt/1"
HISTORICAL_EVIDENCE = "docs/studies/hierarchical-intentions/evidence"
HISTORICAL_MANIFEST = f"{HISTORICAL_EVIDENCE}/source-manifest.json"
HISTORICAL_SOURCE = f"{HISTORICAL_EVIDENCE}/source"
HISTORICAL_FILES = ("check.py", "prototype.py")
# (manifest, target), repository-relative. Every retained-evidence directory belongs here.
TARGETS = (
    ("docs/studies/membership-observation/evidence/sha256.json", "docs/studies/membership-observation/evidence"),
    ("docs/benchmarks/results/2026-09-22/sha256.json", "docs/benchmarks/results/2026-09-22"),
    ("docs/benchmarks/results/2026-12-07-single-root/sha256.json", "docs/benchmarks/results/2026-12-07-single-root"),
    (f"{HISTORICAL_EVIDENCE}/sha256.json", HISTORICAL_EVIDENCE),
    (HISTORICAL_MANIFEST, HISTORICAL_SOURCE),
    ("examples/cooperating-workers/recorded-run.sha256.json", "examples/cooperating-workers/recorded-run.json"),
)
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


class NotRegularFile(ValueError):
    """A retained manifest or evidence entry is not a regular file."""


def read_regular(path):
    """Open directories without following links, then inspect and read the same file descriptor."""
    flags = os.O_RDONLY | os.O_NOFOLLOW
    directory_flags = getattr(os, "O_PATH", os.O_RDONLY) | os.O_NOFOLLOW | os.O_DIRECTORY
    directory = os.open(path.anchor, directory_flags)
    try:
        for part in path.parts[1:-1]:
            child = os.open(part, directory_flags, dir_fd=directory)
            os.close(directory)
            directory = child
        # Avoid opening known special files. The descriptor check also covers a changed entry.
        if not stat.S_ISREG(os.stat(path.name, dir_fd=directory, follow_symlinks=False).st_mode):
            raise NotRegularFile
        try:
            fd = os.open(path.name, flags | os.O_NONBLOCK | os.O_NOCTTY, dir_fd=directory)
        except OSError as error:
            if error.errno == errno.ELOOP:
                raise NotRegularFile from error
            raise
    finally:
        os.close(directory)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise NotRegularFile
        with os.fdopen(fd, 'rb', closefd=False) as stream:
            return stream.read()
    finally:
        os.close(fd)


def verify(root, manifest, target):
    """Return (number of verified paths, failures) for one target."""
    failures = []
    manifest_path, target_path = root / manifest, root / target
    try:
        document = json.loads(read_regular(manifest_path))
    except NotRegularFile:
        return 0, [f"not a regular file: {manifest}"]
    except FileNotFoundError:
        return 0, [f"missing manifest: {manifest}"]
    except NotADirectoryError:
        return 0, [f"not a directory in path: {manifest}"]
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
        algorithm = hashlib.sha1 if len(expected) == 40 else hashlib.sha256
        try:
            digest = algorithm(read_regular(path)).hexdigest()
        except FileNotFoundError:
            failures.append(f"missing: {prefix / name}")
            continue
        except NotADirectoryError:
            failures.append(f"not a directory in path: {prefix / name}")
            continue
        except NotRegularFile:
            failures.append(f"not a regular file: {prefix / name}")
            continue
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


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT, help="tree holding the targets (default: this checkout)")
    parser.add_argument("--pair", nargs=2, action="append", metavar=("MANIFEST", "TARGET"),
                        help="verify TARGET against MANIFEST, both relative to --root (default: every retained target)")
    parser.add_argument("--json", action="store_true", help="print one JSON report instead of the Verified lines")
    args = parser.parse_args()
    reports = []
    for manifest, target in args.pair or TARGETS:
        count, failures = verify(args.root.resolve(), manifest, target)
        # Integrity is all a hash check shows; it says nothing about coverage or review.
        reports.append({"target": target, "manifest": manifest, "integrity": "fail" if failures else "pass",
                        "paths": count, "coverage": "not evaluated", "review": "not evaluated", "failures": failures})
        for failure in failures:
            print(failure, file=sys.stderr)
        if not failures and not args.json:
            print(f"Verified {count} paths in {target}")
    if args.json:
        print(json.dumps(reports))
    return 1 if any(report["failures"] for report in reports) else 0


if __name__ == "__main__":
    sys.exit(main())
