# Historical verdicts

These records preserve the sealed examinations of heads that the pull request later replaced. They are historical. The current decision is the case for `dde46345b01596020f065241e6e3113d93272ba5`.

## Requested head 60970ed3d8113d70b59e1ac2cf109724333449d1

Decision: CHANGES_REQUIRED.

F-1 HIGH CONFIRMED REQUIRED_REPAIR. The shared evidence verifier dropped the descriptor-checked reads from main. Guarded `test/evidence-verifier.py` exited 1 with `AssertionError: []` where `not a regular file: data/schema` was required. A parent-symlink file target verified successfully. A symlink manifest verified successfully. Listed FIFO and listed symlink were still rejected by `lstat`. Guarded `make check-fast` exited 2: `FAIL test/evidence-verifier.py`; `test-tier: 30 suites in 67.4 s, 1 failed, 25 skipped`; no receipt.

Guarded `test/release-verify.py` exited 0 with 25 tests OK. Guarded `test/parity-results.py` exited 0. Those passing suites do not restore the descriptor contract.

Path to READY at that head: restore descriptor-checked reads and pass `test/evidence-verifier.py`.

DELTA_ANCESTOR from `86ef96f7e071055b5aa4577df77acda0faf493fb` was not used. No prior full case for that head had been filed when this examination began.

## Intermediate head 60f342eb279b1b07be08be139e7dbf3f0f88b82b

Decision: CHANGES_REQUIRED.

F-1 is repaired at this head. Guarded `test/evidence-verifier.py` exited 0 with 53 checks passed. Parent-symlink targets failed with `not a directory in path: alias-dir/schema`. A symlink manifest failed with `not a regular file: alias.json`. Guarded check-fast passed: `test-tier: 30 suites in 69.0 s, 0 failed, 25 skipped`.

F-2 MODERATE CONFIRMED REQUIRED_REPAIR. After descriptor restoration, verification of a valid receipt whose path traverses the worker `/work/artifacts` symlink failed with `not a directory in path: receipt.json`. Guarded `test/release-verify.py` exited 1 at `test_arm_worker_retains_signed_identity_on_refusal`, line 634. CI run 48942358315 job 150530203826 `suite (test-shard-4)` failed with the same assertion.

Path to READY at that head: verify the resolved evidence directory, or create the fixture under the real artifacts directory, while keeping descriptor checks. Acceptance: guarded `release-verify.py` passes and `evidence-verifier.py` still passes.

## Current head

The current examination is recorded in `case.json` and the built case papers.
