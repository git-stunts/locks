#!/usr/bin/env python3
"""Exercise release intent and the final remote tag guard without GitHub."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]
SHA = "a" * 40
TAG = "v1.2.3"
MAIN_PUSH = "github.event_name == 'push' && github.ref == 'refs/heads/main'"
PUSH_RELEASE = "github.event_name == 'push' && steps.release_version.outputs.tag != ''"
STAGE = "github.event_name == 'workflow_dispatch'"
RECORD = f"needed=true\nversion=1.2.3\nsource={SHA}\ntag={TAG}\n"

GIT = """#!/bin/sh
printf '%s\n' "git $*" >> "$CALLS"
case "$*" in
    'rev-parse --verify HEAD') printf '%s\n' "$CHECKOUT" ;;
    "show $GITHUB_SHA:bin/git-locks") printf "VERSION='%s'\n" "$VERSION" ;;
    "ls-remote --exit-code --refs origin refs/tags/$RELEASE_TAG")
        if [ "$TAG_STATUS" = 0 ]; then printf '%s\trefs/tags/%s\n' "$GITHUB_SHA" "$RELEASE_TAG"; fi
        if [ "$TAG_STATUS" = 128 ]; then echo 'mock remote lookup failure' >&2; fi
        exit "$TAG_STATUS" ;;
    'config user.name github-actions[bot]' | \
    'config user.email 41898282+github-actions[bot]@users.noreply.github.com' | \
    "tag -a $RELEASE_TAG -m git-locks $RELEASE_VERSION $GITHUB_SHA" | \
    "push origin $RELEASE_TAG") test "$ALLOW_PUBLISH" = 1 ;;
    *) echo "unexpected Git operation: $*" >&2; exit 99 ;;
esac
"""

GH = """#!/bin/sh
printf '%s\n' "gh $*" >> "$CALLS"
if [ "$1" = release ] && [ "$2" = create ] && [ "$3" = "$RELEASE_TAG" ] && [ "$4" = --verify-tag ]; then
    test "$ALLOW_PUBLISH" = 1
    exit
fi
if [ "$1" != api ] || [ "$2" != --paginate ] || [ "$3" != 'repos/example/locks/releases?per_page=100' ] \
    || [ "$4" != --jq ] || [ "$5" != '.[].tag_name' ] || [ "$#" != 5 ]; then
    echo "unexpected GitHub operation: $*" >&2
    exit 99
fi
printf '%s' "$RELEASES"
if [ "$API_STATUS" != 0 ]; then echo "mock API HTTP $API_HTTP" >&2; fi
exit "$API_STATUS"
"""


def execute(script, **overrides):
    with tempfile.TemporaryDirectory() as tmp:
        case = Path(tmp)
        scripts = case / "scripts"
        scripts.mkdir()
        shutil.copyfile(ROOT / "scripts/release-intent.sh", scripts / "release-intent.sh")
        for name, contents in [("git", GIT), ("gh", GH)]:
            shim = case / name
            shim.write_text(contents, encoding="utf-8")
            shim.chmod(0o755)
        (case / "CHANGELOG.md").write_text("## [1.2.3]\nMock release notes.\n", encoding="utf-8")
        output = case / "outputs"
        calls = case / "calls"
        output.touch()
        calls.touch()
        env = dict(
            os.environ, PATH=f"{case}:/usr/bin:/bin", CHECKOUT=SHA, GITHUB_SHA=SHA,
            GITHUB_REPOSITORY="example/locks", GITHUB_OUTPUT=str(output),
            RUNNER_TEMP=str(case), RELEASE_VERSION="1.2.3", RELEASE_TAG=TAG,
            CALLS=str(calls), VERSION="1.2.3", TAG_STATUS="2", API_STATUS="0",
            RELEASES="v1.2.2\n", API_HTTP="403", ALLOW_PUBLISH="0",
        )
        env.update(overrides)
        result = subprocess.run(
            ["bash", "-e", "-o", "pipefail", "-c", script], cwd=case,
            env=env, capture_output=True, text=True, check=False,
        )
        return result, output.read_text(), calls.read_text().splitlines()


def check_preflight(step):
    cases = [
        ("new version", {}, True, RECORD, True),
        ("existing tag", {"TAG_STATUS": "0"}, True, "needed=false\n", False),
        ("existing release", {"RELEASES": f"v1.2.30\n{TAG}\n"}, True, "needed=false\n", True),
        ("similar release tag", {"RELEASES": "v1.2.30\n"}, True, RECORD, True),
        ("invalid version", {"VERSION": "1.2.3-beta"}, False, "", False),
        ("checkout mismatch", {"CHECKOUT": "b" * 40}, False, "", False),
        ("remote tag lookup failure", {"TAG_STATUS": "128"}, False, "", False),
        ("forbidden API lookup", {"API_STATUS": "1"}, False, "", True),
        ("API endpoint missing", {"API_STATUS": "1", "API_HTTP": "404"}, False, "", True),
        ("partial unsuccessful API lookup", {"API_STATUS": "1", "RELEASES": f"{TAG}\n"}, False, "", True),
    ]
    for label, env, success, outputs, looked_up in cases:
        result, actual, calls = execute(step["run"], **env)
        assert (result.returncode == 0, actual) == (success, outputs), (label, result, actual)
        assert any(call.startswith("gh api ") for call in calls) == looked_up, (label, calls)
        if not success:
            assert result.stderr.strip(), (label, result)
        if label in ("invalid version", "checkout mismatch"):
            assert all(not call.startswith("git ls-remote ") for call in calls), (label, calls)
        print(f"PASS {label}")


def check_routing(jobs):
    changes = jobs["changes"]
    release = jobs["release"]
    early = next((step for step in changes["steps"] if step.get("id") == "release_intent"), None)
    assert early is not None, "the changes job has no early release-intent step"
    assert early["if"] == MAIN_PUSH and early["continue-on-error"] is True
    for name in ["needed", "version", "source", "tag"]:
        assert changes["outputs"][f"release-{name}"] == "${{ steps.release_intent.outputs." + name + " }}"
    assert set(release["needs"]) == {
        "changes", "lint-and-test", "unicode-without-en-us", "bash-interpreters",
        "bash-compatibility", "git-compatibility", "rust-core",
    }
    assert " ".join(release["if"].split()) == (
        "github.ref == 'refs/heads/main' && (github.event_name == 'push' || "
        "(github.event_name == 'workflow_dispatch' && inputs.guard-version != ''))"
    )
    staging = {step["name"]: step.get("if") for step in release["steps"] if "name" in step}
    for name in [
        "Validate PublicationGuard stage input", "Stage signed PublicationGuard candidate",
        "Upload staged PublicationGuard files",
    ]:
        assert staging[name] == STAGE
    assert staging["Tag and publish the signed release"] == PUSH_RELEASE
    assert jobs["linux-parity"]["if"] == "github.event_name != 'workflow_dispatch'"
    assert set(jobs["lint-and-test"]["needs"]) == {"suite", "linux-parity"}
    assert " ".join(jobs["rust-candidates"]["if"].split()) == (
        "(github.event_name == 'pull_request' && github.event.pull_request.head.repo.full_name == github.repository && "
        "needs.changes.outputs.rust-packaging == 'true') || "
        "(github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && inputs.rust-candidate)"
    )
    assert jobs["rust-candidate-release"]["if"] == (
        "github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && inputs.rust-candidate"
    )
    return early


def main():
    subprocess.run(["node", str(ROOT / "scripts/require-docker.mjs")], check=True)
    workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())
    jobs = workflow["jobs"]
    check_preflight(check_routing(jobs))
    release = jobs["release"]["steps"]
    handoff = next(step for step in release if step.get("id") == "release_version")
    for status, source, successful, expected in [
        ("true", SHA, True, f"version=1.2.3\ntag={TAG}\n"),
        ("true", "b" * 40, False, ""),
        ("false", "", True, ""),
        ("", "", False, ""),
    ]:
        result, output, calls = execute(
            handoff["run"], RELEASE_NEEDED=status, RELEASE_SOURCE=source,
        )
        assert ((result.returncode == 0), output) == (successful, expected), (status, result, output)
        assert not any(call.startswith("gh ") for call in calls), calls
    late = next(step for step in release if step.get("name") == "Tag and publish the signed release")
    remote = f"git ls-remote --exit-code --refs origin refs/tags/{TAG}"
    api = "gh api --paginate repos/example/locks/releases?per_page=100 --jq .[].tag_name"
    for label, env, success, expected_calls in [
        ("concurrent tag", {"TAG_STATUS": "0"}, True, [remote]),
        ("late Git lookup failure", {"TAG_STATUS": "128"}, False, [remote]),
        ("draft release visible at publication", {"RELEASES": f"{TAG}\n"}, True, [remote, api]),
        ("late release list failure", {"API_STATUS": "1"}, False, [remote, api]),
    ]:
        result, output, calls = execute(late["run"], **env)
        assert (result.returncode == 0) == success and not output, (label, result)
        assert calls == expected_calls, (label, calls)
        print(f"PASS {label}")
    result, _, calls = execute(late["run"], ALLOW_PUBLISH="1")
    assert result.returncode == 0, result
    assert calls[:2] == [remote, api], calls
    assert calls[4:6] == [f"git tag -a {TAG} -m git-locks 1.2.3 {SHA}", f"git push origin {TAG}"], calls
    assert len(calls) == 7 and calls[6].startswith(f"gh release create {TAG} --verify-tag "), calls
    print("PASS eligible source reaches the mocked publish operation")
    print("release intent: preflight, exact handoff, publication guard and dispatch routing passed")


if __name__ == "__main__":
    main()
