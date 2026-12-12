# Watson first deposition

Role: Watson, first deposition.
Manner: plain.
Head: dde46345b01596020f065241e6e3113d93272ba5
Prior exposure: this pass is sequential in one reviewer context. Before writing, the reviewer had already examined ancestor heads of this pull request, including the descriptor-read repair and the earlier signed-parity suite failure. The deposition uses the issue, pull request body, development guide, changelog, and the current commit message as reader-facing materials. It does not use Holmes or Moriarty testimony for this head.

## Audience

- Maintainer deciding whether the signed Linux parity path is ready to merge.
- Operator running the documented launcher against a downloaded signed bundle.
- Consumer of retained parity evidence who later verifies a receipt.

## Available material

- Issue git-stunts/locks#451 acceptance criteria.
- Pull request body for "Verify signed Linux parity candidates before execution".
- `docs/development.md` section "Run parity with a signed Linux candidate".
- `CHANGELOG.md` unreleased entries for #451 and #267.
- Commit message for `dde46345b01596020f065241e6e3113d93272ba5`.
- `docs/testing.md` retained-evidence contract.

## Maintainer

The issue asks for an opt-in path that admits a verified native Linux candidate at the signed digest, refuses a bad signature, changed binary, wrong source, or unsupported target before execution, and records source, target, digest, and signature evidence. It also asks that a missing native signed runner be recorded as pending.

The pull request body still reports verification of earlier heads. It does not report verification of `dde46345b01596020f065241e6e3113d93272ba5`. The body states that required CI gates the merge.

The current commit says `/work/artifacts` is a symlink and that the descriptor-checked verifier refuses directory symlinks in the path, so the signed ARM fixture now uses `/evidence/artifacts`. A maintainer can tell that the fixture location changed. A maintainer cannot tell from that message whether production verification of evidence written under the documented `/work/artifacts` path still succeeds.

The changelog says retained evidence is read from the opened descriptor after each path component is opened without following symlinks. The development guide tells operators to write signed evidence under `/work/artifacts/<new-directory>`. Those two statements can both be true if verification resolves the documented path first. The guide does not say whether a caller that verifies the documented path without resolving it should succeed.

## Operator

The guide gives a concrete command, requires a clean checkout of the bundle source, independent Cosign and Sigstore root, and `jsonschema` with Draft 2020-12 support. It says each run prints a fresh evidence destination, and that a chosen output is `--output /work/artifacts/<new-directory>`.

An operator can follow the command. The operator is not told to use `/evidence/artifacts`. If the documented path is the supported location, the operator would expect evidence written there to verify.

## Consumer

A consumer of retained evidence uses `test/observation/verify-evidence.py`. The testing guide says the verifier opens each path component without following symlinks and reads from the same regular file descriptor it inspected. A consumer verifying ordinary retained targets in the checkout can follow that command. A consumer verifying a receipt under `/work/artifacts` is not told whether the command resolves that path before the component walk.

## Observations

W-C-1. The documented operator path writes signed evidence under `/work/artifacts`. Assessment: SUPPORTED as a documentation claim.

W-C-2. The pull request body describes verification of earlier heads, not the sealed head. Assessment: SUPPORTED as a description of the body text.

W-C-3. The current commit message says the ARM fixture moved because the verifier refuses directory symlinks in the path. Assessment: SUPPORTED as a description of the commit message. Whether production verification of the documented path still succeeds is not established by the message.

W-F-1. A maintainer reading the commit message could treat the fixture relocation as the complete repair for verification of signed evidence. If production or direct verification of the documented `/work/artifacts` path still refuses a valid receipt, that reader would merge without the remaining behavior being visible from the message.

## Limits

This deposition does not execute the launcher. It does not judge signature cryptography. It records what a reader can and cannot tell from the supplied materials. Prior examination of ancestor heads limits any claim of a fresh first reading.
