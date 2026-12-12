# Moriarty testimony

Role: Moriarty.
Manner: plain.
Phase: initial falsification.
Prior exposure: sequential pass in one reviewer context. I inspected the sealed head and ran probes. I did not use Holmes findings as evidence, though some probes reuse the same extracted checker and scratch observations.

## Execution and isolation basis

Policy probes ran on the host with Python 3.13 against the extracted `ruff_policy_errors` function. Ruff behaviour probes ran on the host with Ruff 0.16.9 in scratch directories under the case store. The subject worktree was not modified. Network was unused for these probes. The pinned Ruff 0.17.6 binary and the guarded worker were not executed. Host Ruff results are evidence about Ruff's configuration behaviour, with a version difference recorded as a limit.

## Attempts

M-A-1: Hypothesis: `--quiet` hides Ruff findings, so a failing lint becomes undiagnosable.
Attacked contract: honest quiet lint.
Method: run host `ruff check --quiet` on a file with an unused import and on a clean file.
Oracle: findings remain visible; clean success is silent; exit status distinguishes failure.
Outcome: NOT_REPRODUCED.
Evidence: quiet failing run printed I001 and F401 and exited 1; quiet clean run printed nothing and exited 0.
Limits: host Ruff 0.16.9, not pinned 0.17.6. Help text for this host binary says `--quiet` prints diagnostics but nothing else.

M-A-2: Hypothesis: `--no-cache` still writes `.ruff_cache`.
Attacked contract: cache-free lint.
Method: compare default `ruff check` with `--no-cache --quiet` in scratch directories.
Oracle: cache directory absent after `--no-cache`.
Outcome: NOT_REPRODUCED.
Evidence: default run created `.ruff_cache`; `--no-cache --quiet` left no cache directory.
Limits: host Ruff 0.16.9. Help text says `--no-cache` disables cache reads; the write observation is from the run.

M-A-3: Hypothesis: an undocumented ignore or exclusion in root `ruff.toml` passes the checker.
Attacked contract: documented reasons for coverage-weakening configuration.
Method: feed undocumented and documented fixtures to the extracted checker.
Oracle: undocumented entries produce a missing-reason diagnostic; documented entries return no errors; live `ruff.toml` returns no errors.
Outcome: NOT_REPRODUCED for the guarded root keys that were tried: ignore, extend-ignore, exclude, extend-exclude, per-file-ignores, extend-per-file-ignores, select, include, extend.
Evidence: `probe-policy-results.json`.
Limits: finite fixture set.

M-A-4: Hypothesis: a nested `ruff.toml` can silence F401 without a root reason.
Attacked contract: coverage cannot be weakened without a documented reason.
Method: scratch tree with root config and `pkg/ruff.toml` containing `[lint] ignore = ["F401"]`; lint `pkg/bad.py` with an unused import.
Oracle: unused import is reported unless a documented root exclusion applies.
Outcome: CONFIRMED_FINDING.
Evidence: nested run printed `All checks passed!` and exited 0. The same file with `--isolated` reported F401 and exited 1.
Finding: M-F-1.
Limits: host Ruff 0.16.9. Current repository has no nested Ruff config.

M-A-5: Hypothesis: `extend` can import undocumented ignores.
Attacked contract: documented reasons for ignored rules.
Method: scratch `ruff.toml` with `extend = "other.toml"` and `other.toml` ignoring F401; lint a file with an unused import.
Oracle: unused import remains visible unless the ignore is documented.
Outcome: CONFIRMED_FINDING.
Evidence: extend run printed `All checks passed!` and exited 0.
Finding: M-F-2.
Limits: host Ruff 0.16.9. A documented `extend` reason would satisfy the current checker.

M-A-6: Hypothesis: `.gitignore` can exclude a Python file with findings from lint.
Attacked contract: wider exclude needs a stated reason.
Method: scratch git repository with `hidden/` ignored and an unused import under `hidden/`.
Oracle: the unused import is reported.
Outcome: CONFIRMED_FINDING.
Evidence: `ruff check --no-cache .` printed `All checks passed!` and exited 0.
Finding: M-F-3.
Limits: host Ruff 0.16.9. This is Ruff's default gitignore behaviour.

M-A-7: Hypothesis: file-level or inline noqa can silence findings without a reason, and the policy checker will not notice.
Attacked contract: noqa reasons after ` - `.
Method: lint scratch files with `# ruff: noqa`, `# flake8: noqa`, and `# noqa: F401` without a reason.
Oracle: such suppressions are rejected or require a reason.
Outcome: CONFIRMED_FINDING for the absence of checker enforcement. Ruff accepted all three suppressions.
Evidence: each noqa probe printed `All checks passed!` and exited 0.
Finding: M-F-4.
Limits: host Ruff 0.16.9. Current tracked noqa lines include ` - ` reasons.

M-A-8: Hypothesis: `include = ["ok.py"]` can drop another file with findings.
Attacked contract: file selection that weakens coverage needs a documented reason.
Method: scratch tree with `include = ["ok.py"]` and an unused import in `bad.py`.
Oracle: either findings remain or the checker requires a reason for `include`.
Outcome: NOT_REPRODUCED as an undocumented bypass of the checker. Include did restrict linting: the scratch run printed `All checks passed!`. The checker requires a reason for `include`.
Evidence: `ruff-include.txt`; probe `undocumented-include`.
Limits: host Ruff 0.16.9.

M-A-9: Hypothesis: a hidden `.ruff.toml` can ignore F401 without the root checker seeing it.
Attacked contract: documented reasons in `ruff.toml`.
Method: scratch directory with only `.ruff.toml` ignoring F401.
Oracle: unused import is reported, or the checker reads that file.
Outcome: CONFIRMED_FINDING as a configuration path outside root `ruff.toml`.
Evidence: hidden-config probe printed `All checks passed!` and exited 0.
Finding: M-F-5.
Limits: host Ruff 0.16.9. The repository currently tracks `ruff.toml`, not `.ruff.toml`. If both exist, Ruff's precedence was not separately measured here.

M-A-10: Hypothesis: the merge dropped either the Ruff policy fixtures or main's host shell-lint checks.
Attacked contract: merge keeps both.
Method: compare HEAD with first parent and `origin/main`.
Oracle: policy function and fixtures match the first parent; host-lint fixture block and `HOOK_STATEMENTS` match `origin/main`.
Outcome: NOT_REPRODUCED.
Evidence: `merge-keep-both.txt` and `policy-fixtures-vs-parent.txt`.

M-A-11: Hypothesis: `lint-python` no longer fails when Ruff is missing or when the recipe ignores findings.
Attacked contract: honest lint.
Method: source inspection of the recipe and the mutation fixtures.
Oracle: missing Ruff exits 1; `|| true` is rejected by the recipe pin.
Outcome: NOT_REPRODUCED by source inspection. The fixtures were not executed in the guarded worker.
Limits: SOURCE only for this attempt.

M-A-12: Hypothesis: a reason comment with an empty explanation satisfies the checker.
Attacked contract: documented reasons.
Method: `exclude = ["generated"] # generated: ` and a whitespace-only reason.
Oracle: missing-reason diagnostic.
Outcome: NOT_REPRODUCED.
Evidence: both probes returned the missing-reason diagnostic.

## Findings

M-F-1: Nested `ruff.toml` can ignore rules for a subdirectory without a root reason comment. Trigger: add a nested config. Audience: maintainers relying on the root guard. Consequence: coverage can be reduced without the new checker reporting it. Severity: LOW. Prevalence: requires adding a nested file; none exists now.

M-F-2: `extend` can inherit undocumented ignores from another file. Trigger: add `extend` with a reason for the key. Consequence: inherited ignores need no per-rule reason. Severity: LOW.

M-F-3: `.gitignore` can exclude Python paths from Ruff without a `ruff.toml` reason. Severity: LOW.

M-F-4: noqa suppressions without reasons are accepted by Ruff and are not checked by `ruff_policy_errors`. Severity: LOW. The contributor guide already required noqa reasons before this change.

M-F-5: A root `.ruff.toml` can configure ignores outside the file the checker reads. Severity: LOW. None is tracked now.

## Faulty probes

None retracted.

## Limits and untried vectors

Pinned Ruff 0.17.6 was not run. Guarded `make lint` was not run. Precedence when both `ruff.toml` and `.ruff.toml` exist was not measured. `pyproject.toml` is absent. Subdirectory `.ruff.toml` files were not separately tried beyond nested `ruff.toml`.

## Stateful coverage

Polling, saved evidence, identity/readiness, and recovery commands are inapplicable to this lint-configuration change. Repository conventions were inspected from `CONTRIBUTING.md`, `AGENTS.md`, and `docs/testing.md`. The native lint path is `make lint` / `lint-container`; CI lint-container success for this head is REPORTED.
