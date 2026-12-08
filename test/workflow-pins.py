#!/usr/bin/env python3
"""Check external action pins and the same-revision Linux parity workflow call."""

import re
import subprocess
import sys
from pathlib import Path

import yaml
from yaml.nodes import MappingNode, Node, ScalarNode, SequenceNode

ROOT = Path(__file__).resolve().parents[1]
PINNED_ENTRY = re.compile(
    r"\s*(?:-\s+)?uses:[ \t]+(?P<ref>[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+@[0-9a-f]{40})  "
    r"# v[0-9]+\.[0-9]+\.[0-9]+"
)
PARITY_WORKFLOW = "./.github/workflows/linux-parity.yml"


def fields(node: Node | None, label: str) -> dict[str, tuple[ScalarNode, Node]]:
    """Read the scalar keys of one workflow mapping."""
    if not isinstance(node, MappingNode):
        raise TypeError(f"{label} must be a YAML mapping")
    entries: dict[str, tuple[ScalarNode, Node]] = {}
    for key, value in node.value:
        if not isinstance(key, ScalarNode) or key.tag == "tag:yaml.org,2002:merge":
            raise ValueError(f"{label} must have explicit scalar keys")
        if key.value in entries:
            raise ValueError(f"{label} contains a duplicate key at line {key.start_mark.line + 1}")
        entries[key.value] = (key, value)
    return entries


def action_entries(document: Node | None) -> list[tuple[ScalarNode, Node, bool]]:
    """Find job and step uses fields in a composed YAML workflow."""
    workflow = fields(document, "workflow")
    if "jobs" not in workflow:
        raise ValueError("workflow must declare jobs")
    actions: list[tuple[ScalarNode, Node, bool]] = []
    jobs = fields(workflow["jobs"][1], "jobs")
    for name, (_, job) in jobs.items():
        job_fields = fields(job, f"job {name}")
        if "uses" in job_fields:
            actions.append((*job_fields["uses"], True))
        if "steps" not in job_fields:
            continue
        steps = job_fields["steps"][1]
        if not isinstance(steps, SequenceNode):
            raise TypeError(f"steps for job {name} must be a YAML sequence")
        for number, step in enumerate(steps.value, start=1):
            step_fields = fields(step, f"step {number} of job {name}")
            if "uses" in step_fields:
                actions.append((*step_fields["uses"], False))
    return actions


def invalid_lines(workflow: str) -> list[int]:
    """Check each action's semantic reference and its literal release comment."""
    lines = workflow.splitlines()
    document = yaml.compose(workflow, Loader=yaml.SafeLoader)
    result: list[int] = []
    for key, value, job_level in action_entries(document):
        number = key.start_mark.line
        if (job_level and isinstance(value, ScalarNode) and value.value == PARITY_WORKFLOW
                and lines[number] == f"    uses: {PARITY_WORKFLOW}"
                and (ROOT / PARITY_WORKFLOW).is_file()):
            continue  # GitHub resolves this workflow from the caller's commit.
        pin = PINNED_ENTRY.fullmatch(lines[number])
        if not isinstance(value, ScalarNode) or pin is None or value.value != pin["ref"]:
            result.append(number + 1)
    return result


def workflow_with_steps(*steps: str) -> str:
    """Make a workflow fixture with one job and the supplied step lines."""
    return "\n".join(["name: provenance-check", "on: push", "jobs:", "  sample:",
                      "    runs-on: ubuntu-latest", "    steps:", *steps])


def verify_fixtures() -> None:
    sha = "a" * 40
    fixtures = [
        ("canonical pin", workflow_with_steps(f"      - uses: example/action@{sha}  # v4.1.2"), []),
        ("tag", workflow_with_steps("      - uses: example/action@v4"), [7]),
        ("branch", workflow_with_steps("      - uses: example/action@main"), [7]),
        ("short SHA", workflow_with_steps("      - uses: example/action@1234567  # v4.1.2"), [7]),
        ("subpath", workflow_with_steps(f"      - uses: example/action/path@{sha}  # v4.1.2"), [7]),
        ("local action", workflow_with_steps("      - uses: ./local-action"), [7]),
        ("parity workflow at step level", workflow_with_steps(f"      - uses: {PARITY_WORKFLOW}"), [7]),
        ("same-revision parity job", f"name: provenance-check\non: push\njobs:\n  sample:\n    uses: {PARITY_WORKFLOW}", []),
        ("other local job", "name: provenance-check\non: push\njobs:\n  sample:\n    uses: ./.github/workflows/other.yml", [5]),
        ("missing release comment", workflow_with_steps(f"      - uses: example/action@{sha}"), [7]),
        ("flow mapping", workflow_with_steps("      - {uses: example/action@v4}"), [7]),
        ("quoted key", workflow_with_steps('      - "uses": example/action@v4'), [7]),
        ("explicit key", workflow_with_steps("      - ? uses", "        : actions/checkout@v4"), [7]),
        ("run block", workflow_with_steps(
            "      - run: |",
            "          cat <<'YAML_EXAMPLE'",
            "          uses: example/action@v4",
            "          YAML_EXAMPLE",
        ), []),
        ("input mapping", workflow_with_steps(
            f"      - uses: example/action@{sha}  # v4.1.2",
            "        with:",
            "          uses: example/action@v4",
        ), []),
        ("comment", workflow_with_steps("      # uses: example/action@v4", "      - run: echo ready"), []),
        ("reusable workflow", (
            "name: provenance-check\n"
            "on: push\n"
            "jobs:\n"
            "  sample:\n"
            "    uses: example/repo/.github/workflows/ci.yml@v4"
        ), [5]),
    ]
    errors: list[str] = []
    for label, workflow, expected in fixtures:
        actual = invalid_lines(workflow)
        if actual != expected:
            errors.append(f"{label}: expected invalid lines {expected}, got {actual}")
    if errors:
        raise AssertionError("\n".join(errors))


def main() -> int:
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    verify_fixtures()
    directory = ROOT / ".github/workflows"
    workflows = sorted([*directory.glob("*.yml"), *directory.glob("*.yaml")])
    if not workflows:
        print("workflow pins: no workflow files found", file=sys.stderr)
        return 1

    errors: list[str] = []
    for path in workflows:
        relative = path.relative_to(ROOT)
        try:
            lines = invalid_lines(path.read_text(encoding="utf-8"))
        except yaml.YAMLError as error:
            marked = error.problem_mark if isinstance(error, yaml.MarkedYAMLError) else None
            line = marked.line + 1 if marked else 1
            errors.append(f"{relative}:{line}: invalid workflow YAML")
        except (TypeError, ValueError) as error:
            errors.append(f"{relative}: {error}")
        else:
            errors.extend(f"{relative}:{line}: expected a release SHA pin or the same-revision parity job" for line in lines)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1

    print(f"workflow pins: checked {len(workflows)} workflow file(s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
