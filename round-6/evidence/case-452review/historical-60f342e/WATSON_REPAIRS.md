# Watson recall

Role: Watson, recall.
Manner: plain.
Reviewed head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.
Status: historical.
Prior exposure: this recall is sequential in the same context that wrote the first deposition. It received the frozen first deposition, Holmes and Moriarty testimony, and the provisional findings. It is not a fresh first reading.

## Repair menu

R-1. Finding F-1. Type: CODE. Scope: THIS_CHANGE. Disposition: no remaining action.
The descriptor-checked reader is restored. Acceptance already observed: guarded evidence-verifier exits 0; a symlink manifest fails as a non-regular file; a directory alias fails as a non-directory path component.
Validation: VALIDATED on this head by source comparison with main and by the guarded suite and probe.

R-2. Finding F-2. Type: CODE. Scope: THIS_CHANGE. Disposition: no remaining action.
The loop-variable binding remains present, and guarded lint is silent.
Validation: VALIDATED on this head.

R-3. Finding F-3. Type: PR_BODY. Scope: FOLLOW_UP. Disposition: FOLLOW_UP.
Update the pull request body to name the head it describes. The reader is a maintainer deciding whether the cited receipts belong to the current head. The wrong action would be to treat an earlier receipt as proof of this head. The body also states that required CI gates the merge, which limits that mistake. This is not a required repair for the decision.
Validation: PROPOSED.

R-4. Finding F-4. Type: TEST. Scope: THIS_CHANGE. Disposition: REQUIRED_REPAIR.
Make the ARM retention check able to verify a legitimate receipt written under the worker artifact directory, without accepting symlink manifests or directory aliases as evidence entries. The affected audience is the maintainer who needs the complete-tier suite to pass, and the consumer of the signed-identity retention check.
Acceptance: guarded `test/release-verify.py` exits 0; guarded `test/evidence-verifier.py` exits 0; a symlink manifest and a directory alias still fail closed.
Validation: PROPOSED on this head. The repair is not present at `60f342e`.

## Probe dispositions

P-1. Origin M-A-1. Contract: descriptor-checked retained-evidence reads. Disposition: PROMOTE. `test/evidence-verifier.py` already expresses the contract and passed on this head. The investigative symlink probe stays archived. Validation: EXECUTED.

P-2. Origin M-A-1. Contract: symlink manifests and directory aliases fail closed. Disposition: MINIMIZE_THEN_PROMOTE. The maintained suite already covers those cases. The investigative probe stays archived. Validation: EXECUTED; those cases fail closed.

P-3. Origin M-A-6. Contract: guarded lint is silent. Disposition: ARCHIVE. The lint run is investigative evidence. The repository already maintains `make lint-container`. Validation: EXECUTED.

P-4. Origin M-A-2. Contract: signed identity retention. Disposition: PROMOTE. `test/release-verify.py` already expresses the check and fails on this head. Keep it as the acceptance check for R-4. Validation: EXECUTED; the suite failed.

P-5. Origin M-A-7. Contract: parity reporting. Disposition: ARCHIVE. The suite passed. Validation: EXECUTED.

P-6. Origin M-A-5. Contract: ordinary retained-target hash verification. Disposition: ARCHIVE. Matching digests do not test the descriptor contract. Validation: EXECUTED.

P-7. Origin M-A-3 and M-A-4. Contract: verification of a legitimate receipt under the worker artifact directory. Disposition: MINIMIZE_THEN_PROMOTE. After R-4, the maintained ARM check should verify a legitimate receipt, while a directory alias inside an evidence tree still fails closed. The path and CLI probes stay archived. Validation: PROPOSED pending R-4.

P-8. Origin: contaminated lint run. Disposition: ARCHIVE. The failure came from an untracked probe file in the source archive. It is a faulty probe, not a product regression.

## Audiences

A maintainer cannot treat this head as ready while the complete-tier ARM retention check fails. An operator can still verify a receipt under `/work/artifacts` through the CLI. A consumer of ordinary retained evidence still gets descriptor-checked reads for paths without a symlink ancestor.
