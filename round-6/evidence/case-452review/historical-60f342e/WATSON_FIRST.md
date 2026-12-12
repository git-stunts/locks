# Watson first deposition

Role: Watson, first deposition.
Manner: plain.
Prior exposure: this pass is sequential in one reviewer context. Before writing, the reviewer had already seen the sealed file list, the delta from `60970ed3d8113d70b59e1ac2cf109724333449d1` to `60f342eb279b1b07be08be139e7dbf3f0f88b82b`, the pull request body, and the later restore comment. The deposition uses the issue acceptance criteria, pull request body, development guide, testing guide, changelog, and the reader-facing restore note. It does not use Holmes or Moriarty testimony.

## Audience

- Maintainer deciding whether the signed Linux parity path is ready to merge.
- Operator running the documented launcher against a downloaded signed bundle.
- Consumer of retained parity evidence who later verifies a receipt.

## Available material

- Issue git-stunts/locks#451 acceptance criteria, as recorded for this case.
- Pull request body for "Verify signed Linux parity candidates before execution".
- Pull request comment that the shared `evidence_integrity` module had dropped main's fd-checked `read_regular`, restored in `60f342eb279b1b07be08be139e7dbf3f0f88b82b`.
- `docs/development.md` section "Run parity with a signed Linux candidate".
- `docs/testing.md` section "Retained evidence".
- `CHANGELOG.md` unreleased entries for #451 and #267.

## Maintainer

The issue asks for an opt-in path that admits a verified native Linux candidate at the signed digest, refuses a bad signature, changed binary, wrong source, or unsupported target before execution, and records source, target, digest, and signature evidence. It also asks that source-level renewal stay distinct from CLI evidence, and that a missing native signed runner be recorded as pending.

The development guide tells a maintainer how to invoke the launcher and how to read an architecture refusal. The pull request body reports earlier heads, a historical Cosign run, and pending native Linux x86-64 CLI parity. It does not report verification of the current head `60f342eb279b1b07be08be139e7dbf3f0f88b82b`. The body also says required CI gates the merge.

A maintainer can tell that signed parity is opt-in and that default preview parity is meant to keep working. The restore comment says the shared module dropped descriptor-checked reads and that `60f342e` ports `read_regular` back. A maintainer cannot tell from the pull request body alone whether that restoration now matches the retained-evidence contract in `docs/testing.md`. That claim needs source confirmation and the maintained evidence-verifier suite before merge.

The changelog still records the #267 descriptor check as an unreleased change. It does not describe the later extraction or the restoration. A maintainer reading only the changelog would expect retained-evidence reads to check the opened descriptor.

## Operator

The guide gives a concrete command, requires a clean checkout of the bundle source, independent Cosign and Sigstore root, and `jsonschema` with Draft 2020-12 support. It says each run prints a fresh evidence destination, and that a non-x86-64 worker retains identity and refuses before startup.

An operator can follow the command. The guide says the worker rechecks inventory, checkout, target, and executable bytes before fixtures. An operator reading that sentence would expect the signed candidate to be the binary under test, and would treat `rust_only` source-level renewal as unrun.

The restore of descriptor-checked reads does not change the operator command. An operator does not need a new invocation from the restore note.

## Consumer

A consumer of retained evidence uses `test/observation/verify-evidence.py`. `docs/testing.md` says that, for both manifests and listed files, the verifier opens each path component without following symlinks and reads from the same regular file descriptor it inspected.

A consumer can tell what success and failure lines to expect for ordinary hash mismatches. After the restore, the consumer still cannot tell from the guide whether the shared module actually performs those descriptor checks. The documented contract is clear; the implementation claim needs the suite.

Signed publication also loads `scripts/evidence_integrity.py` before retaining a receipt. A consumer of a published signed receipt would expect that check to refuse the same non-regular and symlink cases that the retained-evidence contract names.

## Observations

W-C-1. The documented operator path is specific enough to attempt a signed run. Assessment: SUPPORTED as a documentation claim, pending source check of the command flags.

W-C-2. The pull request body describes verification of earlier heads, not the sealed head `60f342eb279b1b07be08be139e7dbf3f0f88b82b`. Assessment: SUPPORTED as a description of the body text.

W-C-3. The retained-evidence guide requires descriptor-checked reads of manifests and listed files. Assessment: SUPPORTED as a documentation claim.

W-F-1. The restore comment asserts that `read_regular` was ported back into the shared evidence module. If that assertion is incomplete, a maintainer could merge a remaining regression of retained-evidence reads. This is a reader risk until source inspection and the maintained suite settle it.

## Limits

This deposition does not execute the launcher or the evidence verifier. It does not judge signature cryptography. It records what a reader can and cannot tell from the supplied materials.
