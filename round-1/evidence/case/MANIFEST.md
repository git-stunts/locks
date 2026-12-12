# Evidence manifest

Case: locks-pr-452-60970ed3-r1.
Reviewed head: `60970ed3d8113d70b59e1ac2cf109724333449d1`.
Base and merge-base: `065f79905beda1e4567f9858295e765f991de83b`.
Parent: `86ef96f7e071055b5aa4577df77acda0faf493fb`.
Repository: git-stunts/locks, pull request 452.
Review basis: FULL, after the head advanced from the historical seal.

## Identity

The worktree head, origin branch, and pull request headRefOid matched `60970ed3d8113d70b59e1ac2cf109724333449d1` when the current head was sealed and again after the current-head probes.

Untracked input not attributed to HEAD: `.graft/logs/mcp-runtime.ndjson`, SHA-256 `e4d59cd3c71a204d58630c35a98c4f0cfb45a2fbae91e4185ae043a6cb138383`, 7833 bytes.

Runtime: Docker 29.8.2, linux aarch64. Host Darwin arm64. Guarded commands used `python3 scripts/docker-run.py`.

## Material sources

| Path | Blob | SHA-256 | Bytes |
| --- | --- | --- | --- |
| CHANGELOG.md | 684d65d1406b6e3cacd6a4e357e0ccfd08b9b09a | 83c699b567ff7534c4d2ce751670765a0e5b3c50ad4ee4c71578f6e666531d85 | 111508 |
| docs/development.md | 2ee86cd2a01d526f8d3e0e00ac182d770a79b1c9 | a96055c2e87c547112a58f0ca1cd67ec3589c76e94585953e4e5be677af3415e | 75240 |
| docs/testing.md | 20f926619ae751b652062ad2ddddc865fd305d76 | 762e4bf1c2ca7e932e5acd1d2cfcf71978d77a00cecc3a9abf115010517a532e | 40751 |
| scripts/docker-run.py | a437f9e91ce131df25593a30012eb00a614d7702 | cb790cbcc0b92a60a4405d0f77e30678d5406deee5b05e23c90ea344ea1616f6 | 27362 |
| scripts/evidence_integrity.py | 5866fa790d686cfd9786e0481ea70581c10626c3 | 9cd8ff23803f2c1ce7248594a7818b2bb00be79ea8ba9cc580213da2ac2abe9b | 6210 |
| scripts/linux-parity.py | e1d1ec35b21142da0e8b7897a9b9ead52519f919 | bc0d93067e2316e5b14af9e3a1b3d5ecf68c91d3564805f04e4c4edb02f0bb39 | 25881 |
| scripts/signed-parity-input.py | 92c0a918d1238aaf12efd9321b6f5f96dc952122 | 47f8c55d1ce905884aa2fbbcc04f54986d652838e6df8ecb298f3141e9dee55b | 13358 |
| test/observation/verify-evidence.py | 474649dcea95bd8e4da00bff5166ff26619c4e70 | 8fc57aa30dc0d5617c745b08c44449f63b74d2df50a460c97a843657661bb031 | 3573 |
| test/parity-results.py | 62320946452bf96dd9c6e8731bd1a666b5ecc097 | 529b2da17511bb3cdb6c3492b0d1dda83163e4e1aef3e8734369771fa55262a2 | 16746 |
| test/release-verify.py | 53fd9bed7853e39f980af4040efb6d0a11cc8413 | 71cd4e8b268638353d08e8afb8ed18f266af4b17986701c824797206d2e7ee9b | 58160 |
| test/evidence-verifier.py | 578031012cc0d6960f2b5dbb98f4e00ff8893a62 | a29d75960b6bda019aa1b7903743d0a9c80133086bbbe8064463a901a1ca7073 | 20383 |
| Makefile | be4352ddc10756e28c3397f7a79788cb09c41903 | 77b0431c26a731c9cec6c5b6a2fd159c810e356f2c61e45cc51d60d3c95b1fb7 | 9657 |

Main retained-evidence verifier blob: `c553e724320de24d10b82739010a86e1df3501d7`.
Pull request body SHA-256: `b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770`.

## Executed probes

| Probe | Command | Exit |
| --- | --- | --- |
| evidence-verifier | python3 scripts/docker-run.py python3 test/evidence-verifier.py | 1 |
| lint-container | python3 scripts/docker-run.py make lint-container | 0 |
| release-verify | python3 scripts/docker-run.py python3 test/release-verify.py | 0 |
| parity-results | python3 scripts/docker-run.py python3 test/parity-results.py | 0 |
| symlink-probe | python3 scripts/docker-run.py python3 -c with evidence/moriarty/symlink-probe.py | 0 |
| verify-evidence-cli | python3 scripts/docker-run.py python3 test/observation/verify-evidence.py | 0 |

Working directory for each probe: clean detached worktree of the reviewed head.

## Historical examination

Head `86ef96f7e071055b5aa4577df77acda0faf493fb` was examined before the lint repair landed. That examination is historical. Its papers remain in the earlier case store.

## Withheld

No secrets or private client papers were collected. Home paths in local command records were rewritten to case-relative forms before filing.
