# Holmes verification

Role: Holmes.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: DELTA_ANCESTOR inspection of `60f342eb279b1b07be08be139e7dbf3f0f88b82b..dde46345b01596020f065241e6e3113d93272ba5`, the contracts, callers, and tests that change touches, every prior finding checked anew, and guarded execution on a clean detached scratch clone of the sealed head. Sequential pass. Prior findings were known. Watson, Moriarty, recall, and probe triage were not commissioned.

The delta changes only `test/release-verify.py`. In `test_arm_worker_retains_signed_identity_on_refusal`, `TemporaryDirectory(dir=...)` now uses `/evidence/artifacts` instead of `/work/artifacts`. The added comment states that `/work/artifacts` is a symlink and that the fd-checked verifier refuses directory symlinks in the path.

## Claims

H-C-1. The shared module still opens path components without following symlinks and reads the inspected descriptor.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/evidence_integrity.py` blob `1bf74711cc5adbd1400d7740678d66be7bd75cff` is unchanged from `60f342eb279b1b07be08be139e7dbf3f0f88b82b`. `read_regular` walks every absolute path component with `O_NOFOLLOW` and refuses a directory symlink. Guarded `python3 test/evidence-verifier.py` exited 0 with `evidence verifier: 53 checks passed`.
Limits: concurrent replacement was not raced.

H-C-2. Direct verification of a valid receipt whose path includes the worker `/work/artifacts` symlink still refuses that receipt.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: the path probe printed `artifacts_is_symlink True`, `artifacts_target /evidence/artifacts`, and `artifacts_resolve /evidence/artifacts`. Direct `read_regular` of a fixture under `/work/artifacts` raised `NotADirectoryError`. Direct `verify(output, 'receipt.json', '.')` returned `(0, ['not a directory in path: receipt.json'])`. The same fixture verified after `resolve()` as `(1, [])`. CLI verification of the unresolved root exited 0 with `Verified 1 paths in .`, because `test/observation/verify-evidence.py` calls `verify(args.root.resolve(), manifest, target)`.
Limits: this refusal is the directory-symlink contract. It is not a remaining suite failure on this head.

H-C-3. Direct verification of a valid receipt under `/evidence/artifacts` succeeds, and a directory alias inside that tree is still refused.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: the path probe printed `evidence_artifacts_is_symlink False` and `evidence_artifacts_is_dir True`. Direct `read_regular` succeeded. Direct verify returned `(1, [])`. Verify of a directory alias inside the same temporary directory returned `(0, ['not a directory in path: receipt.json'])`.
Limits: the probe used a synthetic receipt, not a signed candidate receipt.

H-C-4. The signed ARM refusal fixture now verifies its receipt, and guarded `test/release-verify.py` passes.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: the fixture creates its temporary directory under `/evidence/artifacts`, then calls `verify(output, 'receipt.json', '.')`. The focused test `test_arm_worker_retains_signed_identity_on_refusal` exited 0 and reported OK. Guarded `python3 test/release-verify.py` exited 0 and reported `Ran 25 tests in 1.932s` and `OK`.
Limits: the ARM path is the architecture-refusal fixture. Native Linux x86-64 CLI parity was not run.

H-C-5. Guarded Python lint remains silent on this head.
Assessment: SUPPORTED.
Basis: EXECUTED, REPORTED.
Evidence: guarded `make lint-python` exited 0 with no lint diagnostic. CI `suite (lint-container)` succeeded on this head.
Limits: lint success does not establish the signed-parity contract by itself.

H-C-6. Production signed-parity callers do not depend on direct verification through the `/work/artifacts` symlink.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/linux-parity.py` sets `directory = args.output.resolve()` and then verifies through the CLI, which resolves `--root`. Signed output admission requires the resolved path to lie under `Path('/work/artifacts').resolve()`, which is `/evidence/artifacts`. `scripts/docker-run.py` creates `/work/artifacts` as a symlink to `/evidence/artifacts`. `verify_exported_receipt(staged)` verifies the host staging copy. The path probe showed that CLI verification of an unresolved `/work/artifacts` root succeeds after that resolve.
Limits: an external caller that invokes `verify()` directly on an unresolved `/work/artifacts` path would still be refused. No such production caller was found in the examined sources.

H-C-7. The earlier descriptor-read repair remains in place for retained-evidence fixtures whose roots have no symlink ancestors, and symlink manifests and directory aliases still fail closed.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: evidence-verifier passed 53 checks. That suite requires a directory alias to fail as `not a directory in path`. The path probe refused a directory alias inside `/evidence/artifacts`.
Limits: ordinary retained-target CLI verification of the six committed targets was not re-run in this round. The maintained evidence-verifier suite covers those retained targets.

H-C-8. The pull request body still cites verification receipts for earlier heads and does not report verification of `dde46345b01596020f065241e6e3113d93272ba5`.
Assessment: SUPPORTED.
Basis: SOURCE.
Evidence: pull request 452 body SHA-256 `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`. The body names earlier commits and states that required CI gates the merge. It states that native Linux x86-64 CLI parity is pending.
Limits: the body is mutable. This assessment uses the snapshot examined in this case.

## Findings

H-F-1. The earlier missing descriptor reads remain repaired on this head for the maintained retained-evidence suite and the symlink and directory-alias cases.
Status: the prior HIGH finding remains withdrawn after the checks above.

H-F-2. The earlier B023 lint failure remains repaired.
Status: withdrawn on this head. Guarded Python lint exited 0. CI lint-container succeeded.

H-F-3. The pull request body cites verification receipts for earlier heads.
Status: CONFIRMED. Severity: LOW. Disposition candidate: FOLLOW_UP.

H-F-4. The prior finding that direct verification under `/work/artifacts` refused a valid receipt and failed the signed-parity suite is repaired on this head.
Status: the maintained suite now creates that fixture under `/evidence/artifacts`, the focused ARM test passes, and guarded release-verify exits 0. Directory aliases still fail closed. The remaining direct-path refusal through the worker symlink is the recorded descriptor contract.

## Coverage limits

Native signed x86-64 fixture execution was not run. Real Cosign was not invoked in this round. Complete hosted CI was still in progress at examination time; `suite (test-shard-4)`, which runs `test/release-verify.py`, had not finished. A fresh blind code pass of this repair was not performed because no fresh investigator context was available. Untracked `.graft/` output was not attributed to HEAD. Files outside the delta, its touched contracts, and prior findings were not re-examined as a full review. The delta basis names that limit.
