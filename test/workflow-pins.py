#!/usr/bin/env python3
"""Check that workflow action references name full release commit SHAs."""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
USES_ENTRY = re.compile(r"""(?:^\s*(?:-\s+)?|[{,]\s*)(?:uses|"uses"|'uses')\s*:""")
PINNED_ENTRY = re.compile(
    r"\s*(?:-\s+)?uses:[ \t]+[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+@[0-9a-f]{40}  "
    r"# v[0-9]+\.[0-9]+\.[0-9]+"
)


def invalid_lines(workflow: str) -> list[int]:
    """Find action entries that do not use the repository's pin form."""
    return [
        number
        for number, line in enumerate(workflow.splitlines(), start=1)
        if not line.lstrip().startswith("#") and USES_ENTRY.search(line)
        and not PINNED_ENTRY.fullmatch(line)
    ]


def verify_fixtures() -> None:
    sha = "a" * 40
    fixture = [
        f"      - uses: example/action@{sha}  # v4.1.2",
        f"    uses: example/reusable@{sha}  # v4.1.2",
        "      - uses: example/action@v4",
        "      - uses: example/action@main",
        "      - uses: example/action@1234567  # v4.1.2",
        f"      - uses: example/action/path@{sha}  # v4.1.2",
        "      - uses: ./local-action",
        f"      - uses: example/action@{sha}",
        "      - {uses: example/action@v4}",
        '      - "uses": example/action@v4',
        "      # uses: example/action@v4",
    ]
    expected = list(range(3, 11))
    actual = invalid_lines("\n".join(fixture))
    if actual != expected:
        raise AssertionError(f"workflow pin fixtures: expected invalid lines {expected}, got {actual}")


def main() -> int:
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    verify_fixtures()
    directory = ROOT / ".github/workflows"
    workflows = sorted([*directory.glob("*.yml"), *directory.glob("*.yaml")])
    if not workflows:
        print("workflow pins: no workflow files found", file=sys.stderr)
        return 1

    errors = [
        f"{path.relative_to(ROOT)}:{line}: expected owner/repo@<40 hex SHA>  # vX.Y.Z"
        for path in workflows
        for line in invalid_lines(path.read_text(encoding="utf-8"))
    ]
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1

    print(f"workflow pins: checked {len(workflows)} workflow file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
