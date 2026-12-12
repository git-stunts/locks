# Holmes verification

Role: Holmes.
Manner: plain.
Basis: source inspection of the sealed head `86ef96f7e071055b5aa4577df77acda0faf493fb`, plus guarded execution recorded by later probes. This pass is sequential and saw the Watson first deposition.

## Claims

H-C-1. A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path.
Assessment: SUPPORTED for the implemented path, with native x86-64 execution unobserved on this host.
Basis: SOURCE, EXECUTED (release-verify suite).
Evidence: `scripts/signed-parity-input.py` stages the named assets, verifies them, and passes the staged candidate into `scripts/linux-parity.py`. `identify_linux` records the candidate SHA-256 and compares it with `SHA256SUMS`. The guarded `test/release-verify.py` run reported 25 tests OK. That suite uses a Cosign shim and does not execute a native x86-64 signed binary.
Limits: native Linux x86-64 CLI parity remains pending, as the pull request body and issue allow when retained explicitly.

H-C-2. A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs.
Assessment: SUPPORTED for the guarded negative controls in `test/release-verify.py`.
Basis: SOURCE, EXECUTED.
Evidence: `test_linux_parity_selects_only_the_verified_executable` covers source mismatch, changed bytes, wrong identity, missing binary, and missing Linux target. Host verification calls the README Cosign block with the fixed workflow identity. The worker rechecks the pinned verification record, inventory hashes, and candidate identity before startup.
Limits: the suite's Cosign is a shim. Real Cosign rejection of a modified signature is REPORTED in the pull request body for an earlier head, not re-executed here.

H-C-3. The receipt names source, target, executable digest, and signature evidence, and attributes each result to the fixture or source-level test that actually ran.
Assessment: SUPPORTED by source inspection and the architecture-refusal test.
Basis: SOURCE, EXECUTED.
Evidence: `linux-parity.py` writes `signed_candidate`, sets `rust_only.outcome` to `unrun` for source-level renewal, and records `cli_fixtures` with the signed digest. Host publication checks receipt revision, retained verification files, standalone identity, fixture digests, and the receipt inventory. `test_arm_worker_retains_signed_identity_on_refusal` covers that publication path with a simulated ARM worker.
Limits: a native successful fixture run was not executed on this ARM64 Docker host.

H-C-4. Existing default preview inputs and routine CI keep working; signed-candidate parity is an explicit additional path.
Assessment: SUPPORTED for the ordinary runner path remaining the default. Routine CI on this head is not green.
Basis: SOURCE, REPORTED.
Evidence: `scripts/docker-run.py` uses `source_archive()` unless the command starts with `--signed-source`. The signed launcher is a separate script. CI `suite (lint-container)` failed on this head.
Limits: full CI was still in progress or blocked by the lint failure during this case.

H-C-5. The merge of main keeps descriptor-checked evidence reads from main while retaining the shared `evidence_integrity` module.
Assessment: REFUTED.
Basis: SOURCE, EXECUTED.
Evidence: main's `test/observation/verify-evidence.py` defines `read_regular`, which opens path components with `O_NOFOLLOW` and reads the inspected descriptor. The sealed head loads `verify` from `scripts/evidence_integrity.py`, which reads manifests with `manifest_path.read_bytes()` and listed files with `path.read_bytes()` after `lstat`. `docs/testing.md` still states that the verifier opens each path component without following symlinks and reads from the same regular file descriptor. `test/evidence-verifier.py` failed in the guarded worker: the descriptor-type check expected `not a regular file: data/schema` and observed `[]`. A guarded probe accepted a symlink manifest and a directory-alias file target.
Limits: committed retained targets still hash successfully through the CLI. That does not restore the descriptor contract.

H-C-6. Guarded Python lint is silent on this head.
Assessment: REFUTED.
Basis: EXECUTED, REPORTED.
Evidence: guarded `make lint-container` exited 2 with Ruff B023 on `test/release-verify.py` lines 513 for loop variables `worker` and `report`. CI job `suite (lint-container)` failed with the same diagnostics.

H-C-7. The shared module is the verifier used by signed publication.
Assessment: SUPPORTED.
Basis: SOURCE.
Evidence: `scripts/docker-run.py` `verify_exported_receipt` loads the adjacent `evidence_integrity.py`. The launcher freezes that module and the receipt schema from the selected commit.

## Findings

H-F-1. The merge kept a shared evidence module that does not perform the descriptor-checked reads required by main, the retained-evidence tests, and `docs/testing.md`.
Status: CONFIRMED. Severity: HIGH. Origin: INTRODUCED by the merge resolution. Disposition candidate: REQUIRED_REPAIR.

H-F-2. `test/release-verify.py` fails the repository Python lint gate with B023.
Status: CONFIRMED. Severity: MODERATE. Origin: INTRODUCED. Disposition candidate: REQUIRED_REPAIR.

## Coverage limits

Native signed x86-64 fixture execution was not run. Real Cosign was not invoked in this case. Complete CI was not awaited after the lint failure.
