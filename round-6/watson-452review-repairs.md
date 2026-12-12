# Watson recall

Role: Watson, recall.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Prior exposure: this recall is sequential in the same context that wrote the first deposition. It received the frozen first deposition, Holmes and Moriarty testimony, and the provisional findings. It is not a fresh first reading.

## Repair menu

R-1. Finding F-1. Type: CODE. Scope: THIS_CHANGE. Disposition: no remaining action.
Descriptor-checked reads remain present. Acceptance observed again: guarded evidence-verifier exits 0; a symlink manifest fails as a non-regular file; a directory alias fails as a non-directory path component.
Validation: VALIDATED on this head.

R-2. Finding F-2. Type: CODE. Scope: THIS_CHANGE. Disposition: no remaining action.
The loop-variable binding remains present, and guarded lint is silent.
Validation: VALIDATED on this head.

R-3. Finding F-3. Type: PR_BODY. Scope: FOLLOW_UP. Disposition: FOLLOW_UP.
Update the pull request body to name the head it describes. The reader is a maintainer deciding whether the cited receipts belong to the current head. The wrong action would be to treat an earlier receipt as proof of this head. The body also states that required CI gates the merge, which limits that mistake. This is not a required repair for the decision.
Validation: PROPOSED.

R-4. Finding F-4. Type: TEST. Scope: THIS_CHANGE. Disposition: no remaining action on this head.
The ARM fixture is created under `/evidence/artifacts`. Guarded release-verify exits 0. Evidence-verifier exits 0. Symlink manifests and directory aliases still fail closed.
Validation: VALIDATED on this head by the guarded suite and the refusal probes.

No further required repair is proposed. Direct library verification of an unresolved `/work/artifacts` path still refuses the directory symlink. The CLI resolves `--root` and succeeds. Production receipt writing resolves the output directory and verifies through the CLI. Host publication verifies staging paths. After the fixture-path change, no maintained caller requires direct verification through the unresolved alias. That remaining refusal is recorded as a coverage limit.

## Probe dispositions

P-1. Origin M-A-1. Contract: descriptor-checked retained-evidence reads. Disposition: PROMOTE. `test/evidence-verifier.py` already expresses the contract and passed on this head. Validation: EXECUTED.

P-2. Origin M-A-1. Contract: symlink manifests and directory aliases fail closed. Disposition: MINIMIZE_THEN_PROMOTE. The maintained suite already covers those cases. The investigative probes stay archived. Validation: EXECUTED; those cases fail closed.

P-3. Origin M-A-6. Contract: guarded lint is silent. Disposition: ARCHIVE. Validation: EXECUTED.

P-4. Origin M-A-2. Contract: signed identity retention. Disposition: PROMOTE. `test/release-verify.py` already expresses the check and passed on this head. Validation: EXECUTED.

P-5. Origin M-A-7. Contract: parity reporting. Disposition: ARCHIVE. The suite passed. Validation: EXECUTED.

P-6. Origin M-A-5. Contract: ordinary retained-target hash verification. Disposition: ARCHIVE. Validation: EXECUTED.

P-7. Origin M-A-3 and M-A-4. Contract: verification of a legitimate receipt under the worker artifact directory. Disposition: ARCHIVE. The probes record the remaining unresolved-alias refusal and the successful CLI resolution. A maintained test of unresolved library verification through `/work/artifacts` is not required for this decision, because the maintained ARM check now verifies a legitimate receipt on the real directory and still refuses evidence-entry aliases. Validation: EXECUTED.

P-8. Origin M-A-8. Contract: fast-tier feedback. Disposition: ARCHIVE. The local receipt and the hosted receipt are verification records. Validation: EXECUTED and REPORTED.

## Audiences

A maintainer can treat the ARM retention check as passing on this head, subject to complete CI and the recorded coverage limits. An operator can still follow the documented launcher command and can verify a receipt under `/work/artifacts` through the CLI. A consumer of retained evidence still gets descriptor-checked reads.
