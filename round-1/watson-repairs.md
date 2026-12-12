# Watson recall

Role: Watson, recall.
Manner: plain.
Phase: recall.
Prior exposure: I wrote the first deposition in this same context. I then received Holmes testimony, Moriarty testimony, and the provisional adjudication. The first deposition remains unchanged.

## Repair menu

No required repairs.

R-1: Optional follow-up for F-1 and F-5. Type: TEST. Audience: maintainers. Scope: FOLLOW_UP. If nested or hidden Ruff configs become part of the guarded contract, the checker could refuse unexpected config files or scan them. Not required for this decision.

R-2: Optional follow-up for F-2. Type: TEST. Audience: contributors. Scope: FOLLOW_UP. A noqa-reason check would match the existing contributor-guide sentence. Current files already carry reasons.

R-3: Optional follow-up for F-3. Type: TEST. Audience: contributors. Scope: FOLLOW_UP. If inherited files should carry per-rule reasons, the checker would need to read the extended file.

R-4: Optional follow-up for F-4. Type: DOC or TEST. Audience: contributors. Scope: FOLLOW_UP. Gitignore exclusion is default Ruff behaviour, not a `ruff.toml` edit.

R-5: Optional follow-up for F-7. Type: PR_BODY. Audience: maintainers. Scope: FOLLOW_UP. Update the description to cite verification for the current head when those receipts exist. This does not change the lint contract.

R-6: Optional follow-up for F-6. Type: DOC. Audience: contributors. Scope: FOLLOW_UP. The guide could say a matching reason may appear anywhere in `ruff.toml`. Style only.

Nothing is required of maintainers, contributors, or operators for the examined lint contract at this head.

## Probe triage

P-1: Policy fixture replay. Destination: ARCHIVE as investigative evidence. The maintained fixtures already express the intended root-`ruff.toml` contract. Mutation calibration of those fixtures was not repeated here.

P-2: Quiet and cache observations. Destination: ARCHIVE. A maintained test already checks the quiet and cache-free argument list with a stub Ruff. Real Ruff output was observed only on host 0.16.9.

P-3: Nested config, extend, gitignore, noqa, and hidden config probes. Destination: ARCHIVE. They document residual paths. Promotion would expand the contract beyond the current root-`ruff.toml` guard.

P-4: Include restriction probe. Destination: ARCHIVE. The checker already requires a reason for `include`.

P-5: Merge comparison. Destination: ARCHIVE. Source comparison established that both check sets are present.

## Audiences

Maintainer: can read the contract and the current configuration. The stale pull-request description is a merge-record issue, not a missing lint behaviour.

Contributor editing `ruff.toml`: the guide and diagnostics name the required comment forms.

Operator running lint: `--quiet` still prints diagnostics on the observed Ruff. Findings remain usable.
