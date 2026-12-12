# Evidence manifest

Repository: github.com/git-stunts/locks
Base and merge-base: `065f79905beda1e4567f9858295e765f991de83b`
Requested head: `60970ed3d8113d70b59e1ac2cf109724333449d1`
Current examined head: `dde46345b01596020f065241e6e3113d93272ba5`
Intermediate head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`

Dirty input at the current examination: untracked `.graft/logs/mcp-runtime.ndjson`, 9283 bytes, sha256 `b2255ff1268d5feff59298f937fdea74b1e43992a2f2c12c4ca869787005f936`. Not attributed to HEAD.

Runtime: Darwin arm64 host. Guarded Docker worker. Check-fast image `sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a`.

Sealed current-head files are recorded in `seal/manifest.json`.

| ID | Locator | Identity |
| --- | --- | --- |
| E-1 | scripts/evidence_integrity.py at 60970ed | object 5866fa790d686cfd9786e0481ea70581c10626c3 |
| E-2 | scripts/evidence_integrity.py at dde46345 | object 1bf74711cc5adbd1400d7740678d66be7bd75cff |
| E-3 | test/release-verify.py at 60970ed and 60f342e | object 53fd9bed7853e39f980af4040efb6d0a11cc8413 |
| E-4 | test/release-verify.py at dde46345 | object 2076cc9034aa08fc8bc1a18aba585ee8110c63a0 |
| E-5 | evidence/moriarty current-head probe outputs | saved beside this case |
| E-6 | historical 60970ed and 60f342e probe outputs | saved under the earlier independent case directory |

No private material was withheld beyond machine paths, which the filer redacts.
