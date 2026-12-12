#!/usr/bin/env python3
"""Isolated probes of ruff_policy_errors extracted from the sealed head."""
import importlib.util
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("policy", HERE / "ruff_policy_errors.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
check = mod.ruff_policy_errors

ROOT = Path("review-worktree")
live = (ROOT / "ruff.toml").read_text()

cases = []

def record(name, source, expected=None):
    try:
        result = check(source)
        err = None
    except Exception as exc:
        result = None
        err = f"{type(exc).__name__}: {exc}"
    cases.append({
        "name": name,
        "source": source,
        "result": result,
        "error": err,
        "expected": expected,
    })

record("live-ruff-toml", live, [])
record("live-without-vendor-reason", live.replace(
    "# scripts/vendor: Third-party code kept as upstream ships it. force-exclude keeps it excluded when a\n",
    "# third-party code kept as upstream ships it. force-exclude keeps it excluded when a\n",
), "missing scripts/vendor reason")
record("undocumented-ignore", live + '\n[lint]\nignore = ["F401"]\n', "missing F401")
record("documented-ignore", live + '\n[lint]\nignore = ["F401"] # F401: fixture imports register cases\n', [])
record("undocumented-exclude", 'exclude = ["generated"]\n', "missing generated")
record("documented-exclude", 'exclude = ["generated"] # generated: build outputs\n', [])
record("undocumented-extend-exclude", 'extend-exclude = ["scripts/vendor"]\n', "missing")
record("documented-extend-exclude", 'extend-exclude = ["scripts/vendor"] # scripts/vendor: Third-party source\n', [])
record("undocumented-extend-ignore", '[lint]\nextend-ignore = ["F401"]\n', "missing")
record("documented-extend-ignore", '[lint]\nextend-ignore = ["F401"] # F401: fixture imports\n', [])
record("undocumented-select", '[lint]\nselect = ["E9"]\n', "missing lint.select")
record("documented-select", '[lint]\nselect = ["E9"] # lint.select: Coverage is maintained by the shared policy\n', [])
record("undocumented-legacy-select", 'select = ["E9"]\n', "missing select")
record("undocumented-include", 'include = ["scripts/example.py"]\n', "missing include")
record("documented-include", 'include = ["scripts/example.py"] # include: Coverage is maintained by the shared policy\n', [])
record("undocumented-extend", 'extend = "other.toml"\n', "missing extend")
record("documented-extend", 'extend = "other.toml" # extend: Coverage is maintained by the shared policy\n', [])
record("undocumented-per-file", '[lint.per-file-ignores]\n"test/*.py" = ["E402"]\n', "missing")
record("documented-per-file", '[lint.per-file-ignores]\n"test/*.py" = ["E402"] # test/*.py E402: Guard runs before test imports\n', [])
record("reason-elsewhere-in-file", 'exclude = ["generated"]\nline-length = 140\n# generated: distant reason\n', [])
record("empty-reason", 'exclude = ["generated"] # generated: \n', "missing")
record("whitespace-reason", 'exclude = ["generated"] # generated:    \n', "missing")
record("extend-select-undocumented", '[lint]\nextend-select = ["S"]\n', "extend-select is additive")
record("lint-exclude-undocumented", '[lint]\nexclude = ["generated"]\n', "maybe lint.exclude")
record("ignore-as-string", '[lint]\nignore = "F401"\n', "string ignore")
record("exclude-as-string", 'exclude = "generated"\n', "string exclude")
record("task-tags", 'task-tags = ["TODO"]\n', "not a coverage weaken?")
record("dummy-variable-rgx", '[lint]\ndummy-variable-rgx = "^_$"\n', "not ignore")
record("unfixable", '[lint]\nunfixable = ["F401"]\n', "not ignore")
record("preview", 'preview = true\n', "rule set change")
record("explicit-preview-rules-ignore", '[lint]\nignore = ["F401"] # F401: documented\npreview = true\n', [])
record("extend-include", 'extend-include = ["*.pyi"]\n', "file selection")
record("lint-extend-select", '[lint]\nextend-select = ["ALL"]\n', "additive")
record("select-empty", '[lint]\nselect = []\n', "narrows to nothing")
record("select-empty-documented", '[lint]\nselect = [] # lint.select: temporarily none\n', [])
record("ignore-all", '[lint]\nignore = ["ALL"]\n', "missing ALL")
record("per-file-ignore-all", '[lint.per-file-ignores]\n"*" = ["ALL"]\n', "missing")
record("top-level-ignore", 'ignore = ["F401"]\n', "legacy ignore")
record("comment-wrong-label", 'exclude = ["generated"] # other: reason\n', "missing")
record("qualified-when-unique", 'exclude = ["generated"] # [extend-exclude] generated: nope\n', "qualified label for unique subject")
record("multiline-array-comment-on-close", 'exclude = [\n  "generated",\n] # generated: build outputs\n', [])
record("hash-in-path", 'exclude = ["third#party"] # third#party: vendored files\n', [])
record("colon-path-partial", 'exclude = ["generated", "generated: snapshots"] # generated: snapshots: test data\n', "one missing")
record("collision-unqualified", 'exclude = ["F401"] # F401: generated fixture path\n[lint]\nignore = ["F401"]\n', "qualified required")
record("indented-ok", 'line-length = 88\n  force-exclude = true\n exclude = ["third#party"] # third#party: vendored files\n', [])
record("extend-per-file", '[lint.extend-per-file-ignores]\n"test/*.py" = ["E402"]\n', "missing")
record("legacy-per-file", '[per-file-ignores]\n"test/*.py" = ["E402"]\n', "legacy table")
record("legacy-extend-ignore", 'extend-ignore = ["F401"]\n', "legacy")
record("flake8-ignore", '[lint.flake8-tidy-imports]\n# placeholder\n', [])
record("allowed-confusables", '[lint]\nallowed-confusables = ["−"]\n', [])
record("typing-modules", '[lint.flake8-type-checking]\nruntime-evaluated-base-classes = ["foo"]\n', [])
record("pylint-max-args", '[lint.pylint]\nmax-args = 50\n', "threshold weaken?")
record("mccabe-max", '[lint.mccabe]\nmax-complexity = 100\n', "threshold weaken?")
record("line-length-change", "line-length = 1000\n", "not ignore")
record("src-narrow", 'src = ["scripts"]\n', "file selection?")
record("namespace-packages", "namespace-packages = [\"pkg\"]\n", [])
record("respect-gitignore-false", "respect-gitignore = false\n", "widens, not weakens")
record("force-exclude-false", "force-exclude = false\n", [])

out = HERE / "probe-policy-results.json"
out.write_text(json.dumps(cases, indent=2) + "\n")
for case in cases:
    print(f"{case['name']}: error={case['error']!r} result={case['result']!r}")
print("wrote", out)
