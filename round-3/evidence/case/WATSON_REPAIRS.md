# Watson recall

Role: Watson, recall.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: frozen first deposition, Holmes testimony, Moriarty testimony, and the probe outputs. New-context recall is not claimed; this is the same sequential reviewer.

## Repair menu

W-R-1 / R-1. Prior repair of F-1. No further edit is required on this head. Acceptance already observed: evidence-verifier exits 0, and symlink manifests and directory aliases fail closed. Validation: VALIDATED by guarded execution.

W-R-2 / R-2. Prior repair of F-2. No further edit is required on this head. Acceptance already observed: guarded lint-container exits 0. Validation: VALIDATED by guarded execution.

W-R-3 / R-3. F-3. Update the pull request body to name the current head and the checks actually run for it. Audience: maintainers. Scope: FOLLOW_UP. Type: PR_BODY. A maintainer reading the body sees earlier-head receipts and could treat those receipts as current-head evidence. The body also states that required CI gates the merge. Disposition: FOLLOW_UP. Validation: PROPOSED.

W-R-4 / R-4. F-4. Optional follow-up: resolve the supplied evidence root before descriptor-checked reads, matching the CLI, while continuing to refuse symlink components inside that root. Audience: callers that verify the documented `/work/artifacts` path directly. Scope: FOLLOW_UP. Type: CODE. The remaining refusal does not block the maintained suite, CLI verification, or the production receipt path, which resolves the directory first. Disposition: FOLLOW_UP. Acceptance if later repaired: direct verification of a valid receipt under `/work/artifacts` succeeds; symlink manifests and directory aliases inside the evidence tree still fail closed; guarded release-verify still exits 0. Validation: PROPOSED.

## Probe triage

W-P-1 / P-1. evidence-verifier. Destination: PROMOTE. The maintained suite already expresses the descriptor-read contract and passed.

W-P-2 / P-2. symlink probe. Destination: MINIMIZE_THEN_PROMOTE. The maintained suite already covers symlink manifests and directory aliases. Those cases failed closed.

W-P-3 / P-3. lint-container. Destination: ARCHIVE. Lint evidence for this head. The setup failures are archived separately.

W-P-4 / P-4. release-verify. Destination: PROMOTE. The maintained suite expresses signed-identity publication and passed on this head.

W-P-5 / P-5. parity-results. Destination: ARCHIVE. The suite passed.

W-P-6 / P-6. retained-target CLI. Destination: ARCHIVE. Ordinary retained-target hashes verified.

W-P-7 / P-7. artifacts-symlink probe. Destination: ARCHIVE as investigative evidence. A later maintained check could verify a receipt under `/work/artifacts` through the direct entry point if R-4 is taken. That destination stays PROPOSED and is not required for this decision.

## Audiences

A maintainer can treat the signed path as having passed the guarded suite on this head, while still needing CI. An operator can keep using the documented `/work/artifacts` output path; CLI verification resolves that path. A consumer using the CLI can verify ordinary retained targets. A caller that verifies `/work/artifacts` directly still sees a refusal of a valid receipt.

## Limits

Native Linux x86-64 CLI parity remains pending. The fresh blind code pass was not performed.
