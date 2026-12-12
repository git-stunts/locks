# Holmes verification

Role: Holmes.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Basis: delta inspection of `60f342eb279b1b07be08be139e7dbf3f0f88b82b..dde46345b01596020f065241e6e3113d93272ba5`, the contracts and tests that change touches, prior findings checked anew, and guarded execution on a clean detached worktree of the current head. Sequential pass. Prior findings were known.

The delta changes only `test/release-verify.py`. The signed ARM fixture now creates its temporary directory under `/evidence/artifacts` instead of `/work/artifacts`.

## Claims

H-C-1. The shared module still opens path components without following symlinks and reads the inspected descriptor.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/evidence_integrity.py` is unchanged from `60f342eb279b1b07be08be139e7dbf3f0f88b82b` (blob `1bf74711cc5adbd1400d7740678d66be7bd75cff`). Guarded `test/evidence-verifier.py` exited 0 with 53 checks passed. The symlink probe rejected a symlink manifest as `not a regular file: alias.json` and a directory-alias file target as `not a directory in path: alias-dir/schema`.
Limits: concurrent replacement was not raced.

H-C-2. Direct verification of a valid receipt under `/work/artifacts` succeeds.
Assessment: REFUTED.
Basis: SOURCE, EXECUTED.
Evidence: `/work/artifacts` is a symlink to `/evidence/artifacts`. Direct `verify(output, 'receipt.json', '.')` on a fixture under `/work/artifacts` returned `(0, ['not a directory in path: receipt.json'])`. The same fixture verified after `resolve()`. The CLI verified it because it resolves the root. Direct verification of a fixture under `/evidence/artifacts` returned `(1, [])`. A directory alias inside that resolved tree still failed as `not a directory in path: alias-dir/schema`.
Limits: CLI verification of the documented location succeeded in the probe. `scripts/linux-parity.py` resolves the output directory and verifies through the CLI. Host export verification uses paths under the resolved checkout evidence directory.

H-C-3. Guarded Python lint remains silent on this head.
Assessment: SUPPORTED.
Basis: EXECUTED, REPORTED.
Evidence: guarded `make lint-container` exited 0 on the clean sealed tree. CI `suite (lint-container)` passed on this head. An earlier lint run exited 2 because probe scripts copied into the scratch tree were linted; that run is a setup failure, not a product result.

H-C-4. The earlier descriptor-read regression remains repaired for retained-evidence fixtures whose roots have no symlink ancestors.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: evidence-verifier passed. Ordinary retained-target CLI verification printed six Verified lines.

H-C-5. The signed candidate admission harness passes on this head.
Assessment: SUPPORTED.
Basis: EXECUTED.
Evidence: guarded `test/release-verify.py` exited 0 and reported 25 tests OK in 2.163s. The ARM refusal test now writes under `/evidence/artifacts`, so its direct `verify(output, 'receipt.json', '.')` call no longer walks the `/work/artifacts` symlink.

H-C-6. The host launcher still pins the README Cosign workflow identity and issuer, and the offline worker still rechecks the pinned verification record.
Assessment: SUPPORTED.
Basis: SOURCE, EXECUTED.
Evidence: `scripts/signed-parity-input.py` still uses workflow `https://github.com/git-stunts/locks/.github/workflows/ci.yml@refs/heads/main` and issuer `https://token.actions.githubusercontent.com`. The guarded release-verify suite, which covers signature refusal, modified or missing binary, wrong source or target, and architecture refusal, passed.
Limits: a live Cosign run against a downloaded release bundle was not repeated on this head. Native Linux x86-64 execution was not observed.

H-C-7. The pull request body reports verification of the sealed head.
Assessment: REFUTED.
Basis: SOURCE.
Evidence: the body cites earlier heads and does not name `dde46345b01596020f065241e6e3113d93272ba5`. Body SHA-256 is `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`.

## Findings

H-F-1. Prior F-1 remains withdrawn. Descriptor-checked reads are present, and the maintained suite passes.

H-F-2. Prior F-2 remains withdrawn. Guarded lint passed on the clean tree.

H-F-3. Prior F-3 remains. The pull request body still cites earlier-head receipts.

H-F-4. Direct verification of a valid receipt under the documented `/work/artifacts` path still refuses that receipt because the path contains a directory symlink. The earlier suite failure is gone after the fixture relocation. Production receipt verification resolves the directory and uses the CLI, which also resolves. The remaining direct-call refusal is recorded for adjudication.

## Coverage limits

Native Linux x86-64 CLI parity was not observed. A live Cosign verification of a downloaded bundle was not repeated on this head. Complete hosted CI was still running when inspected. The fresh blind code pass was not performed in this role.
