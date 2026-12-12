# Holmes verification

Role: Holmes.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: DELTA_ANCESTOR from `60f342eb279b1b07be08be139e7dbf3f0f88b82b`. Source inspection of the sealed head, the fixture-path delta, and guarded execution on a detached worktree of this head. This pass is sequential. It saw the frozen Watson first deposition and the historical examination of `60f342e`.

The delta changes only `test/release-verify.py`. The ARM retention fixture now uses `tempfile.TemporaryDirectory(dir='/evidence/artifacts')` and a comment that `/work/artifacts` is a symlink which the descriptor-checked verifier refuses.

Round 3 is above the default round budget of 2. The head advanced after the sealed examination of `60f342e`, and filing requires the current head. No CRITICAL or HIGH finding remained open after the historical examination if F-1 stayed withdrawn and F-4 was MODERATE.

## Claims

H-C-1. The shared module keeps descriptor-checked evidence reads from main while retaining `evidence_integrity`.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/evidence_integrity.py` is unchanged from `60f342e`. `read_regular` matches main at `065f79905beda1e4567f9858295e765f991de83b`, SHA-256 `3f0182d6fdfd4d3c13a112c14621c2ebe2fdf5ea8c0dd908cafa8af108c8195b`. Guarded `python3 test/evidence-verifier.py` exited 0 and printed `evidence verifier: 53 checks passed`. A guarded probe refused a symlink manifest as `not a regular file: alias.json` and a directory alias as `not a directory in path: alias-dir/schema`. A second guarded probe refused a parent-directory symlink for a listed file and for a manifest, a listed FIFO, and a listed symlink. Hosted fast receipt for this commit passed `test/evidence-verifier.py`.
Limits: concurrent replacement between inspection and read was not raced.

H-C-2. The maintained ARM retention check can verify a legitimate receipt written for that test, and the complete release-verification suite passes.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: the fixture directory is `/evidence/artifacts`, the real directory behind the worker alias. Guarded `python3 test/release-verify.py` exited 0, ran 25 tests in 2.284s, and printed `OK`. The earlier failure at the unresolved `/work/artifacts` path is absent from this run.
Limits: complete hosted CI shard 4 was still pending when this claim was assessed. The local guarded suite is the executed check of the same file.

H-C-3. Direct verification of a valid receipt under an unresolved `/work/artifacts` path succeeds.
Assessment: REFUTED for the unresolved library call. SUPPORTED after resolution, and for the CLI.
Basis: SOURCE, EXECUTED.
Evidence: `/work/artifacts` remains a symlink to `/evidence/artifacts`. Direct `verify()` of a receipt under `/work/artifacts/<temp>/run` returned `[0, ["not a directory in path: receipt.json"]]`. The same path after `resolve()` returned `[1, []]`. A second probe wrote a receipt-schema fixture under `/work/artifacts` and observed the same unresolved refusal; the resolved path returned `[3, []]`. CLI `--root` of an unresolved `/work/artifacts` receipt exited 0 and printed `Verified 1 paths in .`. `linux-parity.py` resolves the output directory before writing, then verifies through the CLI, which resolves `--root`. Host publication calls `verify_exported_receipt` on staging under the host receipts directory.
Limits: a future direct library caller that passes the unresolved alias would still be refused. That refusal follows the no-follow walk of a directory symlink component.

H-C-4. Guarded Python lint remains silent on this head.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED, REPORTED.
Evidence: `prepare()` still binds `worker` and `report` as defaults. Guarded `make lint-container` exited 0. CI `suite (lint-container)` passed on this head.
Limits: none beyond the observed lint runs.

H-C-5. Ordinary retained-target hash verification still succeeds.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: guarded `test/observation/verify-evidence.py` exited 0 and verified six retained targets: 89, 6, 108, 8, 2, and 1 paths.
Limits: matching digests do not by themselves prove descriptor checks.

H-C-6. A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path.
Assessment: SUPPORTED for the implemented path, with native x86-64 execution unobserved on this host.
Basis: SOURCE, EXECUTED.
Evidence: the release-verification suite passed, including signature refusal, changed binary, wrong source, unsupported target, and ARM identity retention. `linux-parity.py` selects the verified candidate and records its digest. Native Linux x86-64 CLI parity remains pending in the pull request body, which the issue allows when retained explicitly.
Limits: this ARM64 Docker host cannot execute the x86-64 candidate. The harness uses a Cosign shim. Real Cosign was not re-executed here.

H-C-7. A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs.
Assessment: SUPPORTED for the guarded negative controls.
Basis: SOURCE, EXECUTED.
Evidence: `test/release-verify.py` exited 0 with those cases included.
Limits: the suite's Cosign is a shim.

H-C-8. The receipt names source, target, executable digest, and signature evidence, and attributes each result to the fixture or source-level test that actually ran.
Assessment: SUPPORTED by source inspection and the passing ARM retention check.
Basis: SOURCE, EXECUTED.
Evidence: the ARM test asserts retained identity digest, `rust_startup.outcome` of `unrun`, and unrun cells after refusal. Host publication checks receipt revision, retained verification files, standalone identity, and fixture digests.
Limits: a native successful fixture run was not executed on this ARM64 Docker host.

H-C-9. Existing default preview inputs and routine CI keep working; signed-candidate parity is an explicit additional path.
Assessment: SUPPORTED for the ordinary runner path remaining the default.
Basis: SOURCE, REPORTED.
Evidence: `scripts/docker-run.py` uses the ordinary source archive unless the command starts with `--signed-source`. Guarded parity-results exited 0. Complete CI was still in progress during this assessment.
Limits: complete CI is the merge gate and was not finished at assessment time.

H-C-10. The pull request body reports verification of this head.
Assessment: REFUTED.
Basis: SOURCE.
Evidence: the body, SHA-256 `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`, cites earlier heads and does not name `dde46345b01596020f065241e6e3113d93272ba5`.
Limits: the body also states that required CI gates the merge.

H-C-11. A clean fast-tier receipt exists for this head.
Assessment: SUPPORTED.
Basis: EXECUTED, REPORTED.
Evidence: local clean checkout of this commit wrote `.test-results/check-fast/dde46345b01596020f065241e6e3113d93272ba5.json` with `test-tier: 30 suites in 73.1 s, 0 failed, 25 skipped`. Hosted fast run 48942836462 succeeded. The downloaded receipt names commit `dde46345b01596020f065241e6e3113d93272ba5`, exit code 0, and summary `test-tier: 30 suites in 161.5 s, 0 failed, 25 skipped`. It includes `PASS test/evidence-verifier.py` and skips `test/release-verify.py`.
Limits: the fast tier is feedback. Complete CI remains the merge gate.

## Findings

H-F-1. Prior F-1 remains repaired. Descriptor-checked reads match main, the maintained suite passes, and symlink manifests and directory aliases fail closed.

H-F-2. Prior F-2 remains repaired. Guarded lint is silent, and the loop-variable binding is still present.

H-F-3. Prior F-3 remains. The pull request body cites earlier-head receipts and does not report verification of this head. Severity LOW. Disposition FOLLOW_UP.

H-F-4. Prior F-4 is repaired on this head if the acceptance checks hold. The ARM fixture is created under the real artifacts directory. Guarded release-verify exits 0. Evidence-verifier exits 0. Symlink manifests and directory aliases still fail closed.

## Coverage limits

Native signed x86-64 fixture execution was not run. Real Cosign was not invoked in this case. The fresh blind code pass was not performed because no fresh investigator context was available. Complete hosted CI was still in progress at assessment. Direct library verification through the unresolved `/work/artifacts` alias still refuses a valid receipt; maintained callers on this head do not require that unresolved call.
