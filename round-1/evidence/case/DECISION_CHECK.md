# Decision check

Role: checker.
Manner: plain.
Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the checker is the same sequential reviewer who sealed the heads, wrote the depositions, ran the probes, and drafted the case. The front office did not author the pull request.
Reviewed head: `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Draft decision: CHANGES_REQUIRED.

## Checked items

F-1. HOLDS.
Evidence reopened: `scripts/evidence_integrity.py` lines 65 and 101 read by pathname; `test/observation/verify-evidence.py` loads that module; `docs/testing.md` lines 328-332 require descriptor-checked reads; guarded `test/evidence-verifier.py` exited 1 with `AssertionError: []`; the symlink probe accepted a symlink manifest and a directory-alias file target. The adverse-consequence rule is met: the retained-evidence contract is violated, and merging would lose an integrity check that main ships. REQUIRED_REPAIR is justified. HIGH is justified by that integrity loss. The finding is open and prevents READY.

F-2. HOLDS as withdrawn.
Evidence reopened: current `test/release-verify.py` line 512 binds `worker` and `report`; guarded `make lint-container` exited 0; `test/release-verify.py` reported 25 tests OK. The historical defect is absent from the current head.

F-3. HOLDS as a LOW follow-up.
Evidence reopened: the pull request body cites earlier commits and does not name `60970ed3d8113d70b59e1ac2cf109724333449d1`. The body also states that required CI gates the merge. FOLLOW_UP is appropriate. A LOW follow-up does not prevent the decision.

R-1. HOLDS as a proposed repair.
The proposed edit restores descriptor-checked reads in the shared module and keeps `verify` as the shared entry point. Acceptance checks match the maintained suite and the observed failures. The repair is not claimed as implemented.

R-2. HOLDS as already present and validated on this head.
No remaining action.

R-3. HOLDS as a follow-up.
The proposed body update names the reader and the limited wrong action. It is not required for this decision.

C-1 through C-4. HOLDS within the stated limits.
The signed-path claims are supported by source and the guarded harness. Native x86-64 execution, real Cosign, and complete CI remain coverage limits. Those limits do not erase F-1.

C-5. HOLDS as REFUTED.
The merge-resolution claim is contradicted by source and execution.

C-6. HOLDS.
Guarded lint is silent on the current head.

P-1 through P-6. HOLDS.
P-1 and P-2 name maintained destinations and remain proposed until R-1 is checked. P-3 through P-6 are archival. No probe graduation is required for this decision.

Path to READY. HOLDS.
The remaining required repair is R-1 of F-1. Completing that repair, and rechecking the affected claims on the resulting head, is the path to READY.

Decision. HOLDS.
No CRITICAL disqualifier was established. Decision-critical evidence for F-1 is present. CHANGES_REQUIRED matches the open required repair and the open HIGH finding. READY is withheld. BLOCKED is not warranted: the defect is a repairable integrity regression, and ordinary hash verification of committed targets still succeeds. INVESTIGATION_REQUIRED is not warranted: the missing descriptor check is established.

Coverage limits remain visible: native Linux x86-64 CLI parity is pending; the fresh blind code pass was not performed; complete hosted CI was not awaited.

## Recommendation

Issue CHANGES_REQUIRED as drafted.

No errata are proposed. No seeded cross-examination was assigned.
