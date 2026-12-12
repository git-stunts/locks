# Holmes verification

Role: Holmes.
Manner: plain.
Reviewed head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.
Status: historical. The pull request head later advanced to `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: DELTA_ANCESTOR from `60970ed3d8113d70b59e1ac2cf109724333449d1`. Source inspection of the sealed head, the restore delta, and guarded execution on a detached worktree of this head. This pass is sequential. It saw the frozen Watson first deposition and the prior examination of `60970ed3`.

The delta changes only `scripts/evidence_integrity.py`. It restores `NotRegularFile` and `read_regular`, and reads manifests and listed files through that function.

## Claims

H-C-1. The merge of main keeps descriptor-checked evidence reads from main while retaining the shared `evidence_integrity` module.
Assessment: SUPPORTED for the restored reader and the maintained descriptor suite.
Basis: SOURCE, EXECUTED.
Evidence: `read_regular` at this head matches main's function at `065f79905beda1e4567f9858295e765f991de83b`, SHA-256 `3f0182d6fdfd4d3c13a112c14621c2ebe2fdf5ea8c0dd908cafa8af108c8195b`. The function opens `path.anchor`, walks intermediate components with `O_NOFOLLOW|O_DIRECTORY`, inspects the final name without following links, opens that name with `O_RDONLY|O_NOFOLLOW`, checks `fstat`, and reads that descriptor. `verify()` uses `read_regular` for the manifest and each listed file. Guarded `python3 test/evidence-verifier.py` exited 0 and printed `evidence verifier: 53 checks passed`. A guarded probe refused a symlink manifest as `not a regular file: alias.json` and a directory alias as `not a directory in path: alias-dir/schema`.
Limits: concurrent replacement between inspection and read was not raced. Direct verification of a receipt whose unresolved root walks through `/work/artifacts` is a separate claim.

H-C-2. Guarded Python lint remains silent on this head.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `test/release-verify.py` still binds `worker` and `report` as default arguments of `prepare()`. Guarded `make lint-container` exited 0 after an untracked probe file was removed from the probe worktree. The earlier contaminated lint failure named unused imports in that probe file and is not a product result.
Limits: this observes the local guarded lint target.

H-C-3. The signed-input harness still passes after the descriptor-read restoration.
Assessment: REFUTED.
Basis: EXECUTED.
Evidence: guarded `python3 test/release-verify.py` exited 1. It ran 25 tests. `test_arm_worker_retains_signed_identity_on_refusal` failed at line 634: `AssertionError: Lists differ: ['not a directory in path: receipt.json'] != []`. Complete CI run 48942358315, shard 4, reproduced the same assertion. Hosted fast run 48942354768 succeeded for this commit and skipped `test/release-verify.py`, which is complete-tier only. Receipt summary: `test-tier: 30 suites in 121.8 s, 0 failed, 25 skipped`.
Limits: the other 24 tests in that run did not report a failure.

H-C-4. Direct verification of a valid receipt under `/work/artifacts` succeeds.
Assessment: REFUTED for an unresolved root. SUPPORTED after `resolve()`.
Basis: SOURCE, EXECUTED.
Evidence: the path probe recorded `/work/artifacts` as a symlink to `/evidence/artifacts`. Direct `verify()` of a receipt written under `/work/artifacts/<temp>/run` returned `[0, ["not a directory in path: receipt.json"]]`. The same path after `resolve()` returned `[1, []]`. A receipt under `/tmp` verified unresolved and resolved. CLI `verify-evidence.py --root /work/artifacts/<temp>/run --pair receipt.json .` exited 0 and printed `Verified 1 paths in .`, because the CLI calls `verify(args.root.resolve(), ...)`.
Limits: the probe wrote a minimal hash manifest, not a full signed receipt. The maintained ARM test failed on the same refusal text for a real signed-identity receipt.

H-C-5. Ordinary retained-target hash verification still succeeds.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: guarded `test/observation/verify-evidence.py` exited 0 and verified six retained targets: 89, 6, 108, 8, 2, and 1 paths.
Limits: matching digests do not by themselves prove descriptor checks. Those checks are covered by H-C-1.

H-C-6. A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path.
Assessment: SUPPORTED for the implemented path, with native x86-64 execution unobserved on this host.
Basis: SOURCE, and EXECUTED through the guarded release-verification harness except for the ARM retention assertion.
Evidence: `scripts/linux-parity.py` resolves the output directory, writes the signed identity, and verifies the pending receipt through the CLI with `--root`. The ARM refusal path retains identity and refuses before startup. The maintained assertion that the retained receipt verifies then failed on this head.
Limits: native Linux x86-64 CLI parity remains pending, as the issue allows when retained explicitly.

H-C-7. The pull request body reports verification of this head.
Assessment: REFUTED.
Basis: SOURCE.
Evidence: the body, SHA-256 `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`, cites earlier heads `d6d5288`, `faf0b51`, and `d2e043b`. It does not name `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.
Limits: the body also states that required CI gates the merge.

## Findings

H-F-1. Prior finding F-1, pathname reads of retained evidence, is repaired on this head. Descriptor-checked reads match main, the maintained suite passes, and symlink manifests and directory aliases fail closed.
Status: the earlier HIGH defect is absent from this head.

H-F-2. Prior finding F-2, Ruff B023, remains repaired. Guarded lint is silent.
Status: withdrawn defect remains absent.

H-F-3. Restoring `read_regular` leaves the maintained ARM retention check unable to verify a legitimate receipt written under the worker artifact alias. The worker creates `/work/artifacts` as a symlink. `read_regular` refuses to follow that directory symlink. The test calls `verify()` on the unresolved path. Complete-tier `test/release-verify.py` fails, and CI shard 4 fails with it.
Status: CONFIRMED. Severity: MODERATE. Origin: INTRODUCED by the restoration relative to the maintained check. Disposition candidate: REQUIRED_REPAIR.

## Coverage limits

Native signed x86-64 fixture execution was not run. Real Cosign was not invoked in this case. The fresh blind code pass was not performed because no fresh investigator context was available. This examination is historical after the head advanced.
