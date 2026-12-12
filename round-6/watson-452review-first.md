# Watson first deposition

Role: Watson, first deposition.
Manner: plain.
Reviewed head: `dde46345b01596020f065241e6e3113d93272ba5`.
Prior exposure: this pass is sequential in one reviewer context. Before writing, the reviewer had already examined ancestor head `60f342eb279b1b07be08be139e7dbf3f0f88b82b`, including the restored descriptor reader and the failing ARM retention assertion. The deposition uses the issue acceptance criteria, pull request body, development guide, testing guide, changelog, and the current commit message. It does not use Holmes or Moriarty testimony for this head.

## Audience

- Maintainer deciding whether the signed Linux parity path is ready to merge.
- Operator running the documented launcher against a downloaded signed bundle.
- Consumer of retained parity evidence who later verifies a receipt.

## Available material

- Issue git-stunts/locks#451 acceptance criteria, as recorded for this case.
- Pull request body for "Verify signed Linux parity candidates before execution".
- Commit message `fix: create signed arm fixture under the real artifacts directory`.
- `docs/development.md` section "Run parity with a signed Linux candidate".
- `docs/testing.md` section "Retained evidence".
- `CHANGELOG.md` unreleased entries for #451 and #267.

## Maintainer

The issue asks for an opt-in path that admits a verified native Linux candidate at the signed digest, refuses a bad signature, changed binary, wrong source, or unsupported target before execution, and records source, target, digest, and signature evidence. It also asks that source-level renewal stay distinct from CLI evidence, and that a missing native signed runner be recorded as pending.

The development guide tells a maintainer how to invoke the launcher and how to read an architecture refusal. The pull request body reports earlier heads, a historical Cosign run, and pending native Linux x86-64 CLI parity. It does not report verification of `dde46345b01596020f065241e6e3113d93272ba5`. The body also says required CI gates the merge.

The current commit message says the signed ARM fixture is created under the real artifacts directory. A maintainer can tell that this is a test-fixture path change. The message does not say whether the maintained release-verification suite now passes, or whether descriptor-checked reads still refuse symlink manifests and directory aliases.

The changelog still records the #267 descriptor check as an unreleased change. A maintainer reading only the changelog would expect retained-evidence reads to check the opened descriptor.

## Operator

The guide gives a concrete command, requires a clean checkout of the bundle source, independent Cosign and Sigstore root, and `jsonschema` with Draft 2020-12 support. It says each run prints a fresh evidence destination, and that a non-x86-64 worker retains identity and refuses before startup.

An operator can follow the command. The fixture-path change does not alter the operator command. An operator does not need a new invocation from this commit.

## Consumer

A consumer of retained evidence uses `test/observation/verify-evidence.py`. `docs/testing.md` says that, for both manifests and listed files, the verifier opens each path component without following symlinks and reads from the same regular file descriptor it inspected.

A consumer can tell what success and failure lines to expect for ordinary hash mismatches. The documented contract remains clear. Whether the shared module still performs those descriptor checks needs the maintained suite.

## Observations

W-C-1. The documented operator path is specific enough to attempt a signed run. Assessment: SUPPORTED as a documentation claim, pending source check of the command flags.

W-C-2. The pull request body describes verification of earlier heads, not the sealed head `dde46345b01596020f065241e6e3113d93272ba5`. Assessment: SUPPORTED as a description of the body text.

W-C-3. The retained-evidence guide requires descriptor-checked reads of manifests and listed files. Assessment: SUPPORTED as a documentation claim.

W-F-1. The current commit message asserts that the signed ARM fixture is created under the real artifacts directory. If that change leaves the maintained suite failing, or weakens symlink refusal, a maintainer could treat the suite as repaired before the checks settle it.

## Limits

This deposition does not execute the launcher or the evidence verifier. It does not judge signature cryptography. It records what a reader can and cannot tell from the supplied materials.
