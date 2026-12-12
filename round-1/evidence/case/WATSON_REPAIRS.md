# Watson recall

Role: Watson, recall.
Manner: plain.
Reviewed head: `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Prior exposure: this recall continues the same sequential context. It received the frozen first deposition, Holmes testimony, Moriarty testimony, and the provisional findings. It is not a fresh first reading.

## Provisional findings received

F-1. The merge kept `scripts/evidence_integrity.py` as the retained-evidence reader. That module reads manifests and listed files by pathname after `lstat`. Main opens each path component without following symlinks and reads the inspected descriptor. The maintained evidence-verifier suite fails. A symlink manifest and a directory alias verify.
Status: CONFIRMED. Severity: HIGH. Disposition: REQUIRED_REPAIR.

F-2. Historical head `86ef96f7e071055b5aa4577df77acda0faf493fb` failed Ruff B023 in `test/release-verify.py`. The current head binds those loop variables, and guarded `make lint-container` exited 0.
Status at the current head: repaired. No remaining repair.

F-3. The pull request body reports verification of earlier heads, not `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Status: CONFIRMED. Severity: LOW. Disposition: FOLLOW_UP.

## Repair menu

R-1. Finding F-1. Type: CODE. Scope: THIS_CHANGE. Disposition: REQUIRED_REPAIR. Validation: PROPOSED.
Audience: maintainers merging retained-evidence checks, and consumers who later verify a receipt.
Edit: restore descriptor-checked reads in `scripts/evidence_integrity.py` while keeping the shared module used by `test/observation/verify-evidence.py` and signed publication. Open each path component without following symlinks, inspect the opened descriptor, and read that same descriptor. Reject a non-regular manifest, a symlink manifest, and a directory alias in the path.
Rationale: the merge message said the shared module already contained those reads. Source and execution show that it does not. Merging this head would replace main's reader with a weaker one.
Effort: small to moderate, because main already contains `read_regular` and the maintained tests already express the contract.
Dependencies: keep `verify` as the shared entry point. Do not drop the module split.
Acceptance: guarded `python3 test/evidence-verifier.py` exits 0. A symlink manifest fails as a non-regular file. A directory alias fails as a non-directory path component. Ordinary retained targets still verify. Signed publication continues to call the shared module.
Adverse consequence: the change violates the retained-evidence contract in `docs/testing.md` and the closed requirement from issue 267. A consumer can accept evidence that main refuses. That is a loss of integrity for retained evidence.

R-2. Finding F-2. Type: TEST. Scope: THIS_CHANGE. Disposition: ACCEPTED after repair. Validation: VALIDATED on the current head by guarded lint.
Audience: maintainers waiting on the lint gate.
Edit already present: `prepare(worker=worker, report=report)`.
Acceptance observed: guarded `make lint-container` exited 0, and `test/release-verify.py` reported 25 tests OK.
No further action for F-2 on this head.

R-3. Finding F-3. Type: PR_BODY. Scope: FOLLOW_UP. Disposition: FOLLOW_UP. Validation: PROPOSED.
Audience: a maintainer reading the pull request body for current-head evidence.
Edit: report the receipts and checks for the head under review, and keep earlier-head results labeled as historical.
Reader and wrong action: a maintainer could treat the cited earlier receipts as proof of the current head. The body also says required CI gates the merge, which limits that action. The stale citations are therefore a follow-up, not a required repair for this decision.
Acceptance: the body names the current head or states that earlier receipts are historical.

## Probe triage

P-1. Origin: M-A-1. Intended contract: descriptor-checked retained-evidence reads. Disposition: PROMOTE. The maintained suite `test/evidence-verifier.py` already expresses the contract and fails on this head. Keep that suite as the acceptance check for R-1. The destination is already maintained; no new test is required for detection.
Rationale: the oracle follows from `docs/testing.md` and the descriptor checks in the suite, independent of the shared module's current implementation.
Remaining work: after R-1, the same suite must pass.

P-2. Origin: M-A-2. Intended contract: symlink manifests and directory aliases fail closed. Disposition: MINIMIZE_THEN_PROMOTE. The maintained suite already covers a symlink manifest and a directory alias through the CLI. After R-1, those cases remain the regression witnesses. The investigative probe stays archived as case evidence.
Remaining work: confirm the maintained cases fail closed after the repair.

P-3. Origin: M-A-3. Intended contract: guarded lint is silent. Disposition: ARCHIVE. The lint run is investigative evidence of the current head. The repository already maintains `make lint-container`.

P-4. Origin: M-A-4. Intended contract: signed candidate admission. Disposition: ARCHIVE. The harness passed. No new maintained test is proposed from this negative result.

P-5. Origin: M-A-5. Intended contract: parity reporting classification. Disposition: ARCHIVE. The suite passed.

P-6. Origin: M-A-6. Intended contract: ordinary retained-target hash verification. Disposition: ARCHIVE. Matching digests do not test the descriptor contract. The probe remains evidence that ordinary hashes still verify.

## Audiences

A maintainer still needs R-1 before merge. An operator can still follow the signed launcher command. A consumer of retained evidence cannot rely on descriptor-checked reads at this head. Nothing-to-do is not available while F-1 remains open.
