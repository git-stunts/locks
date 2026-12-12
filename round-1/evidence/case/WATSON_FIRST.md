# Watson first deposition

Role: Watson, first deposition.
Manner: plain.
Prior exposure: this pass is sequential in one reviewer context. Before writing, the reviewer had already seen pull request comments, the sealed file list, and the merge commit message. The deposition uses the issue, pull request body, development guide, and changelog as the reader-facing materials. It does not use Holmes or Moriarty testimony.

## Audience

- Maintainer deciding whether the signed Linux parity path is ready to merge.
- Operator running the documented launcher against a downloaded signed bundle.
- Consumer of retained parity evidence who later verifies a receipt.

## Available material

- Issue git-stunts/locks#451 acceptance criteria.
- Pull request body for "Verify signed Linux parity candidates before execution".
- `docs/development.md` section "Run parity with a signed Linux candidate".
- `CHANGELOG.md` unreleased entry for #451.
- `README.md` download verification block, as the documented trust procedure.

## Maintainer

The issue asks for an opt-in path that admits a verified native Linux candidate at the signed digest, refuses a bad signature, changed binary, wrong source, or unsupported target before execution, and records source, target, digest, and signature evidence. It also asks that source-level renewal stay distinct from CLI evidence, and that a missing native signed runner be recorded as pending.

The development guide tells a maintainer how to invoke the launcher and how to read an architecture refusal. The pull request body reports earlier heads, a historical Cosign run, and pending native Linux x86-64 CLI parity. It does not report verification of the current head `86ef96f7e071055b5aa4577df77acda0faf493fb`.

A maintainer can tell that signed parity is opt-in and that default preview parity is meant to keep working. A maintainer cannot tell from the pull request body whether the merge of main kept the retained-evidence checks that main now ships. The merge comment says the shared module already includes descriptor-checked reads. That claim needs source confirmation before merge.

## Operator

The guide gives a concrete command, requires a clean checkout of the bundle source, independent Cosign and Sigstore root, and `jsonschema` with Draft 2020-12 support. It says each run prints a fresh evidence destination, and that a non-x86-64 worker retains identity and refuses before startup.

An operator can follow the command. The guide does not say that the host Python environment must be able to import the frozen receipt verifier's dependencies. That is stated as a jsonschema requirement, which is enough to attempt the run.

The guide says the worker rechecks inventory, checkout, target, and executable bytes before fixtures. An operator reading that sentence would expect the signed candidate to be the binary under test, and would treat `rust_only` source-level renewal as unrun.

## Consumer

A consumer of retained evidence uses `test/observation/verify-evidence.py`. After this change, that command still prints the same success and failure lines for ordinary hash mismatches. A consumer cannot tell from the guide whether receipt verification still opens files without following links.

## Observations

W-C-1. The documented operator path is specific enough to attempt a signed run. Assessment: SUPPORTED as a documentation claim, pending source check of the command flags.

W-C-2. The pull request body describes verification of earlier heads, not the sealed head. Assessment: SUPPORTED as a description of the body text.

W-F-1. The merge note asserts that descriptor-checked reads already live in the shared evidence module. If that assertion is false, a maintainer could merge a regression of retained-evidence reads. This is a reader risk until source inspection settles it.

## Limits

This deposition does not execute the launcher. It does not judge signature cryptography. It records what a reader can and cannot tell from the supplied materials.
