# Historical verdicts

Requested sealed head `60f342eb279b1b07be08be139e7dbf3f0f88b82b`: CHANGES_REQUIRED.

At that head, restoration of `read_regular` repaired the earlier descriptor-read defect. The maintained ARM retention check then failed because the fixture path traversed the worker `/work/artifacts` symlink. Guarded `test/release-verify.py` exited 1. CI shard 4 reproduced `not a directory in path: receipt.json`. Path to READY was repair of F-4.

Ancestor head `60970ed3d8113d70b59e1ac2cf109724333449d1`: CHANGES_REQUIRED, because the shared evidence verifier had dropped descriptor-checked reads.

Current head `dde46345b01596020f065241e6e3113d93272ba5` is reassessed in the current case. The historical verdicts remain valid only for their recorded artifacts, environment, and examined scope.
