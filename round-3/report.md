# Current findings

Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Decision: READY.

The current head moves the signed ARM fixture to `/evidence/artifacts`. The guarded signed-parity suite passes. Descriptor-checked reads remain in the shared evidence module. No required repair remains open.

## Verified earlier repairs

F-1 remains withdrawn. Guarded `python3 test/evidence-verifier.py` exited 0 with 53 checks passed. A symlink manifest fails as `not a regular file: alias.json`. A directory alias fails as `not a directory in path: alias-dir/schema`.

F-2 remains withdrawn. Guarded `make lint-container` exited 0 on the clean sealed tree. CI `suite (lint-container)` passed on this head.

## F-3. Pull request body cites earlier heads

Status: CONFIRMED. Severity: LOW. Disposition: FOLLOW_UP.

The pull request body reports verification of earlier heads and does not report verification of `dde46345b01596020f065241e6e3113d93272ba5`. The body also states that required CI gates the merge. Update the body when the next head is prepared.

## F-4. Direct verification under `/work/artifacts` refuses a valid receipt

Status: CONFIRMED. Severity: LOW. Disposition: FOLLOW_UP.

`read_regular` walks every absolute path component without following symlinks. `/work/artifacts` is a symlink to `/evidence/artifacts`. Direct `verify()` of a valid receipt under that path returns `not a directory in path: receipt.json`. The CLI resolves the root and verifies the same fixture. Verification after `resolve()` succeeds. `scripts/linux-parity.py` resolves the output directory and verifies through the CLI. The signed ARM fixture now writes under `/evidence/artifacts`, and guarded `test/release-verify.py` exited 0 with 25 tests OK.

A later change may resolve the supplied evidence root before descriptor-checked reads, matching the CLI, while continuing to refuse symlink components inside that root. That change is a follow-up. It is not required for this decision.

## Checks

| Check | Result |
| --- | --- |
| Guarded evidence-verifier | Passed, 53 checks |
| Guarded lint-container | Passed on the clean sealed tree |
| Guarded release-verify | 25 tests OK |
| Guarded parity-results | Passed |
| Guarded retained-target CLI | Six targets verified |
| Symlink and directory-alias probe | Failed closed |
| Artifacts-symlink probe | Direct verification under `/work/artifacts` refused; CLI and resolved verification succeeded |
| Native Linux x86-64 CLI parity | Pending; allowed when retained explicitly |
| Fresh blind code pass of the repairs | Not performed; no fresh context was available |
| Complete hosted CI | Still running when inspected; required CI remains the merge gate |

This round exceeds the default round budget of 2 because the head advanced for reassessment and no CRITICAL or HIGH finding remains open.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. This review does not merge the pull request.
