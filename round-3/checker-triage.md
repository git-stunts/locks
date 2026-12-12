# Decision check

Role: checker.
Manner: plain.
Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the checker is the same sequential reviewer who examined the ancestor heads, ran the probes, and drafted the case. The front office did not author the pull request.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Draft decision: READY.
Case input SHA-256: `ec6defde593199300a0db87a3791580f2b846961ebf4a9c23da931dbf858504b`.

## Checked items

F-1. HOLDS as withdrawn.
Evidence reopened: `read_regular` is present in `scripts/evidence_integrity.py` at blob `1bf74711cc5adbd1400d7740678d66be7bd75cff`; guarded evidence-verifier exited 0 with 53 checks passed.

F-2. HOLDS as withdrawn.
Evidence reopened: guarded `make lint-python` exited 0; CI `suite (lint-container)` succeeded on this head.

F-3. HOLDS as a LOW follow-up.
The body SHA-256 remains `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770` and still cites earlier heads. FOLLOW_UP remains appropriate. A LOW follow-up does not prevent READY.

F-4. HOLDS as withdrawn.
Evidence reopened: `test/release-verify.py` lines 553-555 create the ARM fixture under `/evidence/artifacts`. Guarded release-verify exited 0 with 25 tests OK. The focused ARM test reported OK. The path probe showed `/work/artifacts` is still a symlink, direct verify through that path still refuses, direct verify under `/evidence/artifacts` returns `(1, [])`, and a directory alias inside that tree is refused. Production callers resolve the root or verify the host staging copy. The prior suite failure is repaired. Withdrawal is justified.

R-1 and R-2. HOLDS as already present and validated.

R-3. HOLDS as a follow-up.

R-4. HOLDS as implemented and validated on this head.
The fixture path change addresses the observed suite failure without undoing the directory-alias contract. Guarded release-verify exits 0, evidence-verifier still passes, and directory aliases still fail closed.

C-1. HOLDS.
C-2. HOLDS as REFUTED. Direct verification through the symlink is refused. That refusal is the recorded contract and does not leave the suite failing.
C-3. HOLDS.
C-4. HOLDS.
C-5. HOLDS.
C-6. HOLDS.

P-1 through P-7. HOLDS.
P-1, P-4, and P-6 name maintained checks that passed. P-2 remains covered by the maintained suite. P-3 and P-5 are archived evidence. P-7 is archived because requiring direct verification under `/work/artifacts` to succeed would contradict the directory-symlink refusal contract.

Path to READY. HOLDS.
The path is empty. No required repair remains.

Decision obligations. HOLDS.
Acceptance criteria for signed admission, refusal before execution, receipt identity, guarded negative and positive paths, default preview behavior, and retained descriptor reads are supported within the examined scope. Native Linux x86-64 CLI parity remains pending and is retained explicitly. That pending verification is an allowed coverage limit.

Material reassurances. HOLDS.
The repaired fixture verifies receipts on a real directory. Directory aliases still fail closed. CLI verification still resolves the root.

Required repairs. HOLDS.
No CONFIRMED finding remains REQUIRED_REPAIR. The adverse-consequence rule does not apply to an open required repair on this head.

Decision. HOLDS.
No CRITICAL disqualifier was established. No open CRITICAL or HIGH finding remains. No required repair remains. READY matches the examined evidence. CHANGES_REQUIRED is not warranted. BLOCKED is not warranted. INVESTIGATION_REQUIRED is not warranted for the scoped decision.

Coverage limits remain visible: native Linux x86-64 CLI parity is pending; the fresh blind code pass was not performed; complete hosted CI was not awaited; Watson, Moriarty, recall, and probe triage were not performed. Untracked `.graft/` output was not attributed to HEAD. Round 3 exceeds the default round budget; the prior case had no open CRITICAL or HIGH finding, and this reassessment was explicitly authorized.

## Recommendation

Issue READY as drafted.

No errata are proposed. No seeded cross-examination was assigned.
