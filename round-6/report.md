# Current findings

Examined head: `dde46345b01596020f065241e6e3113d93272ba5`.
Requested sealed head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`, historical.

Decision for the current head: READY.

The requested sealed head is historical CHANGES_REQUIRED. At that head, restoration of descriptor-checked reads repaired the earlier HIGH finding, and the maintained ARM retention check then failed because the fixture path traversed the worker `/work/artifacts` symlink. Guarded `test/release-verify.py` exited 1. CI shard 4 reproduced `not a directory in path: receipt.json`. The path to READY at that head was repair of F-4.

The current head creates that ARM fixture under `/evidence/artifacts`. The delta from the requested head changes only that fixture path and its comment.

## Required repairs

None remain open on the current head.

## Verified repairs

F-1 HIGH, withdrawn after repair. `scripts/evidence_integrity.py` opens path components without following symlinks, checks the descriptor type, and reads that descriptor. `read_regular` matches main. Guarded `test/evidence-verifier.py` reported 53 checks passed. A symlink manifest failed with `not a regular file: alias.json`. A directory alias failed with `not a directory in path: alias-dir/schema`.

F-2 MODERATE, withdrawn after repair. Nested `prepare()` binds `worker` and `report` as defaults. Guarded `make lint-container` exited 0. CI `suite (lint-container)` passed on this head.

F-4 MODERATE, withdrawn after repair. The ARM fixture now uses `/evidence/artifacts`. Guarded `test/release-verify.py` exited 0, ran 25 tests, and printed `OK`. CI shard 4 ran the same suite, 25 tests, and printed `OK`. Evidence-verifier still passed. Symlink manifests and directory aliases still fail closed.

## Open follow-up

F-3 LOW CONFIRMED FOLLOW_UP. The pull request body cites verification of earlier heads and does not report verification of `dde46345b01596020f065241e6e3113d93272ba5`. A maintainer who treats those receipts as current-head evidence would rely on the wrong commit. The body also states that required CI gates the merge. This does not prevent READY.

Proposed repair R-3: update the pull request body to cite verification of the current head.

## Checks

Passed at the current head, guarded worker:

- `test/evidence-verifier.py`: 53 checks passed
- `test/release-verify.py`: 25 tests OK
- `test/parity-results.py`: exit 0
- `test/observation/verify-evidence.py`: six retained targets verified
- `make lint-container`: exit 0
- local clean-checkout fast tier: `test-tier: 30 suites in 73.1 s, 0 failed, 25 skipped`; receipt commit `dde46345b01596020f065241e6e3113d93272ba5`
- hosted fast tier: `test-tier: 30 suites in 161.5 s, 0 failed, 25 skipped`
- CI shard 4: `python3 test/release-verify.py`, 25 tests, `OK`
- CI `suite (lint-container)`: success

The fast tier skips `test/release-verify.py`, which was run separately. A fast-tier pass is feedback. Complete CI remains the merge gate.

## Coverage limits

Direct library verification of a valid receipt under an unresolved `/work/artifacts` path still returns `not a directory in path: receipt.json`. That refusal follows the no-follow walk of a directory symlink component. Resolution and CLI verification succeed. Production receipt writing resolves the output directory and verifies through the CLI. After the fixture-path repair, no maintained caller requires the unresolved call. This remaining refusal is a coverage limit.

Native Linux x86-64 CLI parity remains pending and is allowed when retained explicitly.

The fresh blind code pass was not performed. Fresh investigator contexts were unavailable.

Complete hosted CI was still in progress when last inspected. Required CI remains the merge gate.

Real Cosign was not re-executed in this case. The guarded suite uses a Cosign shim.

Round 3 exceeds the default round budget of 2 because the head advanced after the sealed examination and filing requires the current head. No CRITICAL or HIGH finding remains open.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review.
