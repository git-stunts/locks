# Current findings

Decision: READY for head `54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20`.

This examination covers the guarded Python lint quiet and cache-free behaviour, documented reasons for Ruff exclusions and ignored rules, and the merge of `origin/main` that kept both this pull request's Ruff policy fixtures and main's host shell-lint version and SC2015 checks. It is the Baker Street verdict only.

No finding requires a repair before this scoped decision. Follow-up findings F-1 through F-7 remain open below HIGH severity and do not prevent READY.

## Required repairs

None.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-1 | LOW | CONFIRMED | FOLLOW_UP | A nested `ruff.toml` can ignore rules for files in that directory without a root reason comment. |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | Inline and file-level noqa suppressions are not checked for the documented reason suffix. |
| F-3 | LOW | CONFIRMED | FOLLOW_UP | After `extend` carries a reason for the key, ignores in the extended file are not checked. |
| F-4 | LOW | CONFIRMED | FOLLOW_UP | Ruff's default gitignore handling can exclude Python files from lint without a `ruff.toml` reason. |
| F-5 | LOW | CONFIRMED | FOLLOW_UP | A root `.ruff.toml` can configure ignores while the checker reads only `ruff.toml`. |
| F-6 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | A matching reason comment anywhere in `ruff.toml` satisfies the checker. |
| F-7 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull-request description cites verification for an earlier head. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-1: The policy checker reads root `ruff.toml`. A scratch tree with `pkg/ruff.toml` ignoring F401 caused host Ruff 0.16.9 to report all checks passed for an unused import. The current tree tracks only root `ruff.toml`. Optional later work can refuse unexpected nested config files if that path becomes part of the guarded contract.

F-2: `CONTRIBUTING.md` requires a noqa reason after ` - `. The new checker does not inspect Python sources for that suffix. Current tracked noqa lines include the documented separator. The noqa-reason rule predates this change.

F-3: A documented `extend` key can inherit `ignore = ["F401"]` from another file. The contributor guide requires the `extend` key itself to name that key in its reason comment.

F-4: A scratch repository that gitignored `hidden/` caused Ruff to skip an unused import under that directory. The stated guard is `ruff.toml` exclusions. Current `.gitignore` does not hide tracked Python sources.

F-5: A scratch directory with only `.ruff.toml` ignoring F401 caused host Ruff to report all checks passed. No `.ruff.toml` is tracked at this head.

F-6: A matching reason comment on a later line still satisfies the checker. The reason remains present in the file.

F-7: The description cites a fast-tier receipt and lint-and-test for `c2ba69f0d9c27a46d2a4d804bf9ad523c790715f`. This decision examines the sealed code. Receipt currency is a separate merge-gate item.

## Checks that passed

C-1: `lint-python` invokes the guarded Ruff check with `--no-cache --quiet` and preserves failure behaviour. `make -sn lint-python` printed the Docker guard, the missing-Ruff check, and `ruff check --no-cache --quiet`. The maintained fixture pins the same command.

C-2: The root `ruff.toml` policy checker requires documented reasons for explicit ignores, exclusions, and named selection overrides. Isolated probes returned missing-reason diagnostics for undocumented ignore, exclude, select, include, and extend. Live `ruff.toml` returned no errors. Fixture replay passed.

C-3: The merge kept both the Ruff policy fixtures and main's host shell-lint version and SC2015 checks. The policy function and fixtures match the first parent. The host-lint fixture block and `HOOK_STATEMENTS` match `origin/main`.

C-4: `line-length = 140` has a documented reason in `ruff.toml`.

Host Ruff 0.16.9 `--quiet` printed F401 and I001 diagnostics on failure and printed nothing on success. Default `ruff check` created `.ruff_cache`; `--no-cache --quiet` left no cache directory. CI `suite (lint-container)` success for this head is reported supporting evidence.

## Checks that failed or remained unexamined

No examined acceptance check failed.

Pinned Ruff 0.17.6 was not executed in this case. Full `test/test-shards.py` and guarded `make lint` were not run on the host, because those suites require the guarded Docker worker. Sequential investigator passes were not blind. A fresh checker context was unavailable; the decision check used sequential self-check. A fresh blind code pass was not required for this first examination of the sealed head.

## Evidence

- [Holmes testimony](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/holmes.md)
- [Watson first deposition](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/watson-first.md)
- [Watson recall](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/watson-repairs.md)
- [Moriarty testimony](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/moriarty.md)
- [Decision check](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/checker.md)
- [Case file](https://github.com/git-stunts/locks/blob/baker-street/pr-512/round-1/case.md)

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
