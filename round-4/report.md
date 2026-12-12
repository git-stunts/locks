# Current findings

Examined head: `dde46345b01596020f065241e6e3113d93272ba5`.
Requested head: `60970ed3d8113d70b59e1ac2cf109724333449d1`, historical.
Intermediate head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`, historical.

Decision for the current head: READY.

The requested head is historical CHANGES_REQUIRED. At that head the shared evidence verifier had dropped descriptor-checked reads. The maintained evidence-verifier suite failed, and a parent symlink and a symlink manifest were accepted.

The intermediate head is historical CHANGES_REQUIRED. Descriptor checks were restored, and the maintained ARM receipt test then failed because the fixture path traversed the worker `/work/artifacts` symlink.

## Open follow-up

F-3 LOW CONFIRMED FOLLOW_UP. The pull request body cites verification of earlier heads and does not report verification of the current head. A maintainer who treats those receipts as current-head evidence would rely on the wrong commit. The body also states that required CI gates the merge. This does not prevent READY.

Proposed repair R-3: update the pull request body to cite verification of `dde46345b01596020f065241e6e3113d93272ba5`.

## Verified repairs

F-1 HIGH, withdrawn after repair. At the current head, `read_regular` opens path components without following links, checks the descriptor type, and reads that descriptor. Guarded `test/evidence-verifier.py` reported 53 checks passed. Parent-symlink targets failed with `not a directory in path: alias-dir/schema`. A symlink manifest failed with `not a regular file: alias.json`.

F-2 MODERATE, withdrawn after repair. The ARM fixture now uses `/evidence/artifacts`. Guarded `test/release-verify.py` reported 25 tests OK. Evidence-verifier still passed. Direct verification of an unresolved `/work/artifacts` path still fails with `not a directory in path: receipt.json`. Production receipt verification resolves the output directory first. The evidence CLI resolves `--root`, and CLI verification of a receipt under `/work/artifacts` succeeded.

F-4 LOW, withdrawn after repair. Nested `prepare()` binds `worker` and `report` as defaults. Guarded `make lint-container` exited 0.

## Checks

Passed at the current head, guarded worker:

- `test/evidence-verifier.py`: 53 checks passed
- `test/release-verify.py`: 25 tests OK
- `test/parity-results.py`: exit 0
- `test/observation/verify-evidence.py`: six retained targets verified
- `make lint-container`: exit 0
- `make check-fast`: `test-tier: 30 suites in 73.1 s, 0 failed, 25 skipped`; receipt commit `dde46345b01596020f065241e6e3113d93272ba5`

A hosted fast-tier receipt for the same commit reports `test-tier: 30 suites in 161.5 s, 0 failed, 25 skipped`.

The fast tier skips `test/release-verify.py`, which was run separately. A fast-tier pass is feedback. Complete CI remains the merge gate.

## Coverage limits

Native Linux x86-64 CLI parity remains pending, as the pull request body states. The acceptance criteria allow that pending verification to be retained when a native signed runner is unavailable.

The fresh blind code pass was not performed. Fresh investigator contexts were unavailable.

Complete hosted CI for this head was still running when inspected and was not awaited.

Real Cosign against the historical signed bundle is reported in the pull request body and was not re-executed in this case.

## Historical path

The requested head required restoration of descriptor-checked reads. The intermediate head required the ARM fixture to verify a path that does not traverse the artifacts symlink. Both repairs are present and checked at the current head.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review.
