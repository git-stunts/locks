# Evidence manifest

Repository: github.com/git-stunts/locks
Base and merge-base: `065f79905beda1e4567f9858295e765f991de83b`
Requested sealed head: `60f342eb279b1b07be08be139e7dbf3f0f88b82b`
Current examined head: `dde46345b01596020f065241e6e3113d93272ba5`
Review basis for the current head: DELTA_ANCESTOR from `60f342eb279b1b07be08be139e7dbf3f0f88b82b`

Dirty input at the current examination: untracked `.graft/logs/mcp-runtime.ndjson`. Later observed digest `7048a9a6bc2a8f6b51da059d97b002320edbdd5ecc23687f3a56038acfd711c8`, 18277 bytes. Not attributed to HEAD.

Runtime: Darwin arm64 host. Guarded Docker worker. Local check-fast image `sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a`. Hosted fast image `sha256:2ddc0713db2af57cd76626238e6f3ed85d909ff49cc9976e3417cca6c6a5c36b`.

| ID | Locator | Identity |
| --- | --- | --- |
| E-1 | scripts/evidence_integrity.py at dde46345 | object 1bf74711cc5adbd1400d7740678d66be7bd75cff |
| E-2 | test/release-verify.py at dde46345 | object 2076cc9034aa08fc8bc1a18aba585ee8110c63a0 |
| E-3 | test/release-verify.py at 60f342e | object 53fd9bed7853e39f980af4040efb6d0a11cc8413 |
| E-4 | evidence/manifest/delta.diff | fixture-path change only |
| E-5 | evidence/moriarty current-head probe outputs | saved beside this case |
| E-6 | historical 60f342e probe outputs | saved under the historical case directory |

No private material was withheld beyond machine paths, which the filer redacts. CI logs that contain runner home paths are omitted from the filed archive and summarized in the case.
