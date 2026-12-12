# Holmes verification

Role: Holmes.
Manner: plain.
Reviewed head: `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Basis: source inspection of the current head, the delta from historical head `86ef96f7e071055b5aa4577df77acda0faf493fb`, and guarded execution on a clean detached worktree of the current head. This pass is sequential. It saw the frozen Watson first deposition and the historical examination of the earlier head.

The earlier head advanced during this review. The examination of `86ef96f7e071055b5aa4577df77acda0faf493fb` is historical. The current head differs by one commit that binds loop variables in `test/release-verify.py`.

## Claims

H-C-1. A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path.
Assessment: SUPPORTED for the implemented path, with native x86-64 execution unobserved on this host.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/signed-parity-input.py` stages the named assets, verifies them, and passes the staged candidate into `scripts/linux-parity.py`. The guarded `test/release-verify.py` run on this head reported 25 tests OK. That suite uses a Cosign shim and does not execute a native x86-64 signed binary.
Limits: native Linux x86-64 CLI parity remains pending, as the pull request body and issue allow when retained explicitly.

H-C-2. A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs.
Assessment: SUPPORTED for the guarded negative controls in `test/release-verify.py`.
Basis: SOURCE, EXECUTED.
Evidence: the release-verification suite covers source mismatch, changed bytes, wrong identity, missing binary, and missing Linux target. Host verification calls the README Cosign block with the fixed workflow identity `https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main` and issuer `https://token.actions.githubusercontent.com`.
Limits: the suite's Cosign is a shim. Real Cosign rejection of a modified signature is REPORTED in the pull request body for an earlier head, not re-executed here.

H-C-3. The receipt names source, target, executable digest, and signature evidence, and attributes each result to the fixture or source-level test that actually ran.
Assessment: SUPPORTED by source inspection and the architecture-refusal coverage in the harness.
Basis: SOURCE, EXECUTED.
Evidence: `linux-parity.py` writes `signed_candidate`, sets `rust_only.outcome` to `unrun` for source-level renewal, and records `cli_fixtures` with the signed digest. Host publication checks receipt revision, retained verification files, standalone identity, fixture digests, and the receipt inventory.
Limits: a native successful fixture run was not executed on this ARM64 Docker host.

H-C-4. Existing default preview inputs and routine CI keep working; signed-candidate parity is an explicit additional path.
Assessment: SUPPORTED for the ordinary runner path remaining the default. Complete CI on this head was still pending during the case.
Basis: SOURCE, REPORTED.
Evidence: `scripts/docker-run.py` uses the ordinary source archive unless the command starts with `--signed-source`. The signed launcher is a separate script. Guarded `make lint-container` exited 0 on this head.
Limits: full CI was not awaited.

H-C-5. The merge of main keeps descriptor-checked evidence reads from main while retaining the shared `evidence_integrity` module.
Assessment: REFUTED.
Basis: SOURCE, EXECUTED.
Evidence: main's `test/observation/verify-evidence.py` at `065f79905beda1e4567f9858295e765f991de83b` defines `read_regular`, which opens path components with `O_NOFOLLOW` and reads the inspected descriptor. The current head loads `verify` from `scripts/evidence_integrity.py`, which reads manifests with `manifest_path.read_bytes()` and listed files with `path.read_bytes()` after `lstat`. `docs/testing.md` still states that the verifier opens each path component without following symlinks and reads from the same regular file descriptor. `test/evidence-verifier.py` failed in the guarded worker: the descriptor-type check expected `not a regular file: data/schema` and observed `[]`. A guarded probe accepted a symlink manifest and a directory-alias file target. The later lint commit did not change `scripts/evidence_integrity.py` or `test/observation/verify-evidence.py`.
Limits: committed retained targets still hash successfully through the CLI. That does not restore the descriptor contract.

H-C-6. Guarded Python lint is silent on this head.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: guarded `make lint-container` exited 0. The current head binds `worker` and `report` as default arguments of `prepare()`.
Limits: this observes the local guarded lint target, not the hosted CI job, which was still pending.

H-C-7. The shared module is the verifier used by signed publication.
Assessment: SUPPORTED.
Basis: SOURCE.
Evidence: `scripts/docker-run.py` `verify_exported_receipt` loads the adjacent `evidence_integrity.py`. The launcher freezes that module and the receipt schema from the selected commit.

## Findings

H-F-1. The merge kept a shared evidence module that does not perform the descriptor-checked reads required by main, the retained-evidence tests, and `docs/testing.md`.
Status: CONFIRMED. Severity: HIGH. Origin: INTRODUCED by the merge resolution. Disposition candidate: REQUIRED_REPAIR.

H-F-2. `test/release-verify.py` failed the repository Python lint gate with B023 at historical head `86ef96f7e071055b5aa4577df77acda0faf493fb`. The current head binds the loop variables, and guarded lint is silent.
Status at the current head: the earlier defect is repaired. It is not an open finding on `60970ed3d8113d70b59e1ac2cf109724333449d1`.

## Coverage limits

Native signed x86-64 fixture execution was not run. Real Cosign was not invoked in this case. Complete CI was not awaited. A fresh blind code pass of the lint repair was not performed because no fresh investigator context was available.
