# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK. Prior exposure: the same sequential reviewer collected the evidence and wrote the testimony. Author overlap: none. Fresh checker context was unavailable.

Draft decision: CHANGES_REQUIRED at `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.

This examination is historical. The pull request head later advanced to `dde46345b01596020f065241e6e3113d93272ba5`.

## Checks

F-1. HOLDS as repaired on this head. `read_regular` matches main. Guarded evidence-verifier passed 53 checks. A symlink manifest and a directory alias fail closed. The earlier HIGH finding does not remain open.

F-2. HOLDS as repaired on this head. Nested `prepare()` binds `worker` and `report` as defaults. Guarded lint-container exited 0 after the contaminated probe-file run was set aside.

F-3. HOLDS as FOLLOW_UP. The pull request body cites earlier heads and does not name this head. Severity LOW. It does not by itself require CHANGES_REQUIRED.

F-4. HOLDS as a confirmed required repair. Guarded `test/release-verify.py` exited 1. `test_arm_worker_retains_signed_identity_on_refusal` failed at line 634 with `not a directory in path: receipt.json`. The path probe recorded `/work/artifacts` as a symlink to `/evidence/artifacts`. Unresolved verification of a receipt under that path returned the same refusal. Resolved verification succeeded. CLI verification succeeded because the CLI resolves `--root`. CI shard 4 reproduced the same assertion. Severity MODERATE: the complete-tier suite fails, while CLI verification still succeeds and the refusal rejects valid evidence rather than accepting invalid evidence. The adverse-consequence rule holds because the maintained signed-identity retention check cannot complete and the complete-tier suite fails.

R-4. HOLDS as a proposed repair. Make the ARM retention check able to verify a legitimate receipt written under the worker artifact directory, without accepting symlink manifests or directory aliases as evidence entries. Acceptance: guarded release-verify exits 0; evidence-verifier still exits 0; symlink manifest and directory alias still fail closed. The repair is not present at this head.

P-1 through P-8. HOLDS. The maintained release-verify suite is the acceptance check for R-4. The contaminated lint run is archived as a faulty probe.

Material reassurance: descriptor-checked reads are restored. That reassurance holds for the maintained evidence-verifier contract. It does not cover the ARM retention assertion.

Coverage limit: the fresh blind pass was not performed. That limit stays visible.

Coverage limit: native Linux x86-64 CLI parity remains pending.

Decision: CHANGES_REQUIRED is consistent with the open MODERATE required repair F-4. Path to READY is repair of F-4.

Recommendation: issue CHANGES_REQUIRED as drafted for this historical head.

No sampling was used.
