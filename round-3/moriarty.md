# Moriarty falsification

Role: Moriarty.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Execution: guarded Docker worker through `scripts/docker-run.py` from a clean detached worktree of the sealed head. The checkout is copied into the worker. Host mounts and network are not used for the probes. Sequential pass. Prior findings were known.

## Attempts

M-A-1. Hypothesis: descriptor-checked reads still reject a changed descriptor type and still accept ordinary retained evidence.
Contract: retained-evidence descriptor reads.
Method: `python3 scripts/docker-run.py python3 test/evidence-verifier.py`.
Oracle: exit 0 and the maintained checks pass.
Outcome: NOT_REPRODUCED as a regression. Exit 0. `evidence verifier: 53 checks passed`.
Artifacts: `evidence-verifier.*`.
Limits: this suite uses fixture roots without the worker artifacts symlink.

M-A-2. Hypothesis: a symlink manifest or directory alias inside an evidence tree is accepted.
Contract: no-follow reads of manifests and listed files.
Method: guarded `bs-symlink-probe.py`.
Oracle: symlink manifest and directory aliases fail closed; a regular fixture verifies.
Outcome: NOT_REPRODUCED. Regular fixture returned count 1 with no failures. Symlink manifest failed as `not a regular file: alias.json`. Directory-alias file and manifest failed as `not a directory in path: alias-dir/schema`. Listed symlink failed as `not a regular file: data/schema`.
Artifacts: `symlink-probe.*`.
Limits: one fixture layout.

M-A-3. Hypothesis: guarded lint fails on this head.
Contract: repository lint gate.
Method: `python3 scripts/docker-run.py make lint-container` on the clean sealed tree.
Oracle: exit 0.
Outcome: NOT_REPRODUCED. Exit 0.
Artifacts: `lint-container.*`.
Limits: an earlier run exited 2 because copied probe scripts were present in the scratch tree and Ruff reported BLE001 on `bs-artifacts-symlink-probe.py`. That run is archived as a setup failure. A later retry exited 2 because the Docker worker was busy; that run is also archived as a setup failure.

M-A-4. Hypothesis: the signed-parity suite still fails because direct verification walks `/work/artifacts`.
Contract: signed identity retention and receipt verification.
Method: `python3 scripts/docker-run.py python3 test/release-verify.py`.
Oracle: exit 0.
Outcome: NOT_REPRODUCED as a suite failure. Exit 0. 25 tests OK in 2.163s.
Artifacts: `release-verify.*`.
Limits: the ARM fixture now writes under `/evidence/artifacts`, so this suite no longer calls direct verification through the `/work/artifacts` symlink.

M-A-5. Hypothesis: parity reporting is broken by the evidence changes.
Contract: parity result reporting.
Method: `python3 scripts/docker-run.py python3 test/parity-results.py`.
Oracle: exit 0.
Outcome: NOT_REPRODUCED. Exit 0. `parity reporting and consecutive evidence export checks passed`.
Artifacts: `parity-results.*`.

M-A-6. Hypothesis: ordinary retained targets no longer verify.
Contract: retained-target CLI.
Method: `python3 scripts/docker-run.py python3 test/observation/verify-evidence.py`.
Oracle: exit 0 and Verified lines for the retained targets.
Outcome: NOT_REPRODUCED. Exit 0. Six targets verified.
Artifacts: `../holmes/verify-evidence-cli.*`.

M-A-7. Hypothesis: direct verification of a valid receipt under `/work/artifacts` still refuses that receipt, while resolved and CLI verification succeed.
Contract: verification of signed evidence written at the documented worker location.
Method: guarded `bs-artifacts-symlink-probe.py`.
Oracle: a valid receipt under `/work/artifacts` verifies through the direct entry point; symlink components inside a resolved evidence tree still fail closed.
Outcome: CONFIRMED_FINDING for the direct entry point. `/work/artifacts` is a symlink to `/evidence/artifacts`. Direct `read_regular` raised `NotADirectoryError`. Direct verify returned `(0, ['not a directory in path: receipt.json'])`. Resolved verify returned `(1, [])`. CLI verification of the unresolved root exited 0. Direct verification under `/evidence/artifacts` returned `(1, [])`. A directory alias inside that tree failed as `not a directory in path: alias-dir/schema`.
Artifacts: `artifacts-symlink-probe.*`.
Limits: this probe writes a flat manifest fixture, not a signed receipt. The refusal is the path walk, not the receipt schema.

## Findings

M-F-1. Direct verification of a valid receipt under `/work/artifacts` refuses that receipt. CLI verification and verification after `resolve()` accept the same fixture. The maintained signed-parity suite passes because the ARM fixture now uses `/evidence/artifacts`.

M-F-2. Descriptor checks still reject symlink manifests, directory aliases, and listed symlinks.

## Coverage matrix

| Row | Status | Attempts | Property | Outcome | Untested |
| --- | --- | --- | --- | --- | --- |
| Polling or retry loops | INAPPLICABLE | none | Signed admission does not poll. | N/A | none |
| Saved positive evidence | EXERCISED | M-A-4, M-A-7 | A valid receipt can be verified after publication checks. | Suite passed; direct verification under `/work/artifacts` still refuses. | Native successful signed publication on x86-64. |
| Identity, switch, or readiness decisions | EXERCISED | M-A-1, M-A-2, M-A-4 | Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified. | Descriptor checks hold. Direct verification of the documented symlink path still refuses. | Concurrent replacement between inspection and read. |
| CLI and recovery commands | EXERCISED | M-A-6, M-A-7 | CLI verification resolves the root. | CLI verification of the `/work/artifacts` fixture succeeded. | No generated recovery command is part of this change. |
| Repository conventions | EXERCISED | M-A-1, M-A-3, M-A-4 | Guarded lint, evidence-verifier, and release-verify. | All three passed on the clean tree. | Complete hosted CI. |

## Limits

Native Linux x86-64 CLI parity was not observed. A live Cosign run was not repeated on this head. Complete hosted CI was still running when these probes finished.
