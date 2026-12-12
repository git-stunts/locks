# Evidence manifest

Case: locks-pr-452-dde46345-r3
Head: dde46345b01596020f065241e6e3113d93272ba5
Base: 065f79905beda1e4567f9858295e765f991de83b
Merge base: 065f79905beda1e4567f9858295e765f991de83b
Parent: 60f342eb279b1b07be08be139e7dbf3f0f88b82b
Tree: 47a13fc794f5383bac9d8b6918aeb54d9bc4705c
Review basis: DELTA_ANCESTOR from 60f342eb279b1b07be08be139e7dbf3f0f88b82b to dde46345b01596020f065241e6e3113d93272ba5
Round: 3. This round exceeds the default budget of 2 because the head advanced for reassessment and no CRITICAL or HIGH finding remains open.

## Identity

See `evidence/manifest/identity.txt` and `evidence/manifest/files.json`.
Delta: `evidence/manifest/delta.diff`.

## Dirty inputs

Untracked `.graft/logs/mcp-runtime.ndjson` in the readable worktree, SHA-256 `507bf4c3ac31e409da5dd995f0948a3620cd1d1e3527716a91b435261ba66506`, 11894 bytes. Not attributed to HEAD.

## Runtime

Host Darwin arm64. Docker 29.8.2 linux/arm64. Python 3.12.16 for case scripts. Guarded probes ran through `scripts/docker-run.py` on a detached worktree of the sealed head.

## Not examined again

Unchanged signed-admission files were not re-read in full. The delta inquiry examined the changed hunk, the callers and tests it touches, and every prior finding. Native macOS terminal execution, release-asset publication, and the full parity verdict are outside scope.

## Coverage limits

Native Linux x86-64 CLI parity was not observed. The fresh blind code pass was not performed. Complete hosted CI was still running when inspected.
