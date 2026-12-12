# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: initial verification.
Prior exposure: sequential pass in one reviewer context after Watson's first deposition. I did not use Watson's findings as evidence. I inspected the sealed head and ran isolated probes.

## Reading and execution basis

Read at `54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20`: `Makefile`, `ruff.toml`, `CONTRIBUTING.md`, `docs/testing.md`, `CHANGELOG.md`, `test/test-shards.py`, `scripts/docker/Dockerfile`, `scripts/require-docker.mjs`, `scripts/docker-run.py`, `scripts/hooks/lint-host.sh`, `.github/workflows/ci.yml`, `.gitignore`, and issue #307.

Executed: extracted `ruff_policy_errors` and ran isolated probes with Python 3.13; replayed the repository policy fixtures; compared merge-parent and `origin/main` copies of `test/test-shards.py`; ran `make -sn lint-python` in the review worktree.

Not executed: full `test/test-shards.py` or `make lint`, which require the guarded Docker worker. CI `suite (lint-container)` success for this head is REPORTED from GitHub checks.

## Claims

H-C-1: `lint-python` runs the Docker guard, fails if Ruff is missing, then runs `ruff check --no-cache --quiet`.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: `Makefile` lines 37-40; `make -sn lint-python` printed those three commands; `LINT_PYTHON` in `test/test-shards.py` lines 67-70 pins the same recipe.

H-C-2: Successful `lint-python` suppresses recipe echo with `@` on the guard, the missing-Ruff check, and the Ruff invocation.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `Makefile` lines 38-40.

H-C-3: `--quiet` prints diagnostics and omits success summary text.
Assessment: SUPPORTED for host Ruff 0.16.9; INFERENCE for pinned 0.17.6.
Evidence: `ruff check --help` says `--quiet` prints diagnostics but nothing else. Host probe of a file with unused import under `--quiet` printed F401 and I001 diagnostics and exited 1. A clean file under `--quiet` printed nothing and exited 0. The pinned binary was not executed in this case.

H-C-4: `--no-cache` prevents a `.ruff_cache` directory in the observed host run.
Assessment: SUPPORTED for host Ruff 0.16.9.
Evidence: default `ruff check` created `.ruff_cache`; `ruff check --no-cache --quiet` in a fresh directory left no `.ruff_cache`. Help text says `--no-cache` disables cache reads. The absence of a written cache is from the observed run, not from the help text alone.

H-C-5: Missing Ruff still fails `lint-python` with a diagnostic that names Ruff.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `Makefile` line 39; the lint-python fixture asserts that diagnostic. The fixture itself was not executed here.

H-C-6: A non-zero Ruff exit fails `lint-python` because the recipe invokes Ruff directly.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `Makefile` line 40 has no `|| true`. The fixture mutates `|| true` and expects the recipe check to fail. The fixture also records a failing stub Ruff as a target failure.

H-C-7: The policy checker requires a non-empty reason comment for explicit ignore, extend-ignore, exclude, extend-exclude, and per-file ignore entries in root `ruff.toml`.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: `ruff_policy_errors` lines 424-431; probes `undocumented-ignore`, `undocumented-exclude`, `undocumented-extend-exclude`, `undocumented-extend-ignore`, `undocumented-per-file`, and `extend-per-file` returned missing-reason diagnostics. Documented counterparts returned `[]`. Empty and whitespace-only reasons were rejected.

H-C-8: The policy checker requires a reason for `select`, `lint.select`, `include`, and `extend`.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: probes `undocumented-select`, `undocumented-legacy-select`, `undocumented-include`, `undocumented-extend`, and `select-empty` returned missing-reason diagnostics. Documented counterparts returned `[]`.

H-C-9: The current `ruff.toml` satisfies the policy checker.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: `live-ruff-toml` returned `[]`. Removing the `scripts/vendor` reason produced `ruff.toml needs a comment: # scripts/vendor: reason`.

H-C-10: `line-length = 140` has a documented reason.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `ruff.toml` lines 5-6: "Keep existing single-line fixture imports within Ruff's import-formatting width (I001)." Several tracked import lines exceed 100 characters, which is consistent with that reason. Ruff format was not executed.

H-C-11: The merge kept this pull request's Ruff policy function and fixtures, and kept main's host shell-lint version and SC2015 checks.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: policy function and fixtures at HEAD match first parent `f8ddbd9e81448d8e84270e27bcfc8b8431a72421`. Host-lint fixture block and `HOOK_STATEMENTS` at HEAD match `origin/main`. First parent lacked the SC2015 and version-checked shell-lint checks; `origin/main` lacked `ruff_policy_errors`.

H-C-12: `CONTRIBUTING.md` documents the reason-comment forms, including qualified labels, per-file labels, and reasons for `select`, `include`, and `extend`.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `CONTRIBUTING.md` line 5.

H-C-13: `lint-container` still depends on `lint-python` and later runs `test/test-shards.py`, which applies the policy checker to root `ruff.toml`.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `Makefile` lines 29-33; `test/test-shards.py` line 484.

H-C-14: One reason comment credits at most one setting and subject, and colliding subjects require qualified labels.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: fixture replay passed, including collision, qualified, and literal `[exclude] F401` cases.

H-C-15: The repository policy fixtures still pass against the extracted checker.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: fixture replay printed `fixture replay: PASS`.

H-C-16: CI lint-container succeeded for this head.
Assessment: SUPPORTED as REPORTED.
Evidence: GitHub check `suite (lint-container)` conclusion SUCCESS, completed 2026-12-12T05:36:45Z, run 48937057710.

## Findings and omissions

H-F-1: The policy checker reads only root `ruff.toml`. A nested `ruff.toml` can ignore F401 for files in that directory. Host Ruff 0.16.9 accepted `pkg/bad.py` with unused import when `pkg/ruff.toml` ignored F401. Status: CONFIRMED. Severity: LOW. The current tree has only root `ruff.toml`. The stated guard is `ruff.toml` at the repository root.

H-F-2: `CONTRIBUTING.md` requires an inline `# noqa: <code>` to carry its reason after ` - `. The new checker does not inspect Python sources for noqa reasons. Current tracked noqa lines include that separator. Status: CONFIRMED. Severity: LOW. Origin: the noqa rule predates this change; enforcement was not added here.

H-F-3: After `extend` has a reason, ignores in the extended file are not checked. Host Ruff inherited `ignore = ["F401"]` from `other.toml` and reported no findings. Status: CONFIRMED. Severity: LOW. `CONTRIBUTING.md` requires the `extend` key itself to name that key in its reason comment.

H-F-4: Ruff respects `.gitignore` by default. A scratch tree with `hidden/` in `.gitignore` and an unused import under `hidden/` reported all checks passed. Status: CONFIRMED. Severity: LOW. The stated guard is `ruff.toml` exclusions.

H-F-5: A matching reason comment anywhere in `ruff.toml` satisfies the checker, including a comment on a later line. Status: CONFIRMED. Severity: INFORMATIONAL. The reason is still present in the file.

## Coverage limits

Pinned Ruff 0.17.6 was not executed. Full guarded lint was not executed in this case. Nested-config and gitignore probes used host Ruff 0.16.9. Docker image identity was observed as `git-locks-tests:local` `sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a`; that image was not started.

## Next checks

Moriarty should attempt the same bypasses and the quiet/cache claims. The front office should decide whether residual guard gaps are follow-ups or required repairs.
