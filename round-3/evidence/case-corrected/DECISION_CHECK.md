# Decision check

Role: checker.
Manner: plain.
Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the checker is the same sequential reviewer who examined this head and its ancestors. The front office did not author the pull request.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Draft decision: READY.
Case digest: `68958089093adfbe8b69e916605797420b4bf03ddbde79c97df3b7e1c446bdd2`.

## Decision obligations

F-1. HOLDS as withdrawn. Guarded evidence-verifier exited 0 with 53 checks passed. The symlink probe rejected a symlink manifest and directory aliases. The shared module still contains `read_regular`.

F-2. HOLDS as withdrawn. Guarded lint-container on the clean sealed tree exited 0. CI `suite (lint-container)` passed on this head.

F-3. HOLDS as a LOW follow-up. The pull request body still cites earlier heads. That does not prevent READY.

F-4. HOLDS as a LOW follow-up. Direct verification under `/work/artifacts` still returns `not a directory in path: receipt.json`. CLI verification of that path exited 0. Resolved verification returned `(1, [])`. `scripts/linux-parity.py` resolves the output directory and verifies through the CLI. Guarded release-verify exited 0 with 25 tests OK. The remaining refusal does not meet the required-repair rule for this decision: the CLI contract resolves the root, and the signed path's intended verification succeeds. An open LOW follow-up does not prevent READY. No open CRITICAL or HIGH finding remains.

No demonstrated disqualifier is present. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The pull request body retains that pending status for an earlier run; the current examination did not observe native x86-64 execution.

## Material reassurances

C-1. HOLDS. Descriptor-checked reads are present and exercised.

C-3. HOLDS. Clean-tree lint passed. The earlier lint failure that named the copied probe scripts is a setup failure.

C-4. HOLDS. The signed-input harness passed 25 tests.

C-5. HOLDS for the source pins and the guarded suite. A live Cosign run was not repeated on this head. That limit is disclosed.

The merge keeps descriptor-checked reads in the shared module. That acceptance criterion holds for the maintained retained-evidence checks.

## Required repairs

No REQUIRED_REPAIR finding remains open. R-1 and R-2 are validated historical repairs. R-3 and R-4 are follow-ups.

## Probe dispositions

P-1 through P-7. HOLDS. Maintained suites that express the contracts were executed. Setup failures are archived. P-7 is archived as investigative evidence. A later maintained check for direct verification under `/work/artifacts` is not required for this decision.

## Decision

READY. HOLDS against the recorded acceptance criteria, the executed guarded checks, and the decision rules. Path to READY is empty because no required repair remains. Follow-ups F-3 and F-4 stay batched. Round 3 exceeds the default budget of 2; the prior case has no open CRITICAL or HIGH finding, so the round may continue.

Coverage limits that stay visible: native Linux x86-64 CLI parity pending; fresh blind code pass not performed; complete hosted CI still the merge gate and not complete at inspection; concurrent replacement not raced; live Cosign not repeated on this head.

## Recommendation

Issue READY as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.

## Correction

The pull request body SHA-256 citation was corrected to `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`. The earlier citation included a trailing newline added by a shell capture. The body text is unchanged. Rebuilt case digest: `68958089093adfbe8b69e916605797420b4bf03ddbde79c97df3b7e1c446bdd2`. The READY recommendation still holds.
