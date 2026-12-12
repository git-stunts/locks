# Watson first deposition

Role: Watson, first deposition.
Manner: plain.
Phase: initial reader assessment.
Prior exposure: this pass is sequential in one reviewer context. Before this deposition I had already seen pull-request metadata, issue #307, earlier review comments, and the sealed source. I cannot claim a blind first reading. I did not read Holmes or Moriarty testimony, because those passes had not yet been written.

## Audience

Three audiences matter.

1. A maintainer deciding whether the sealed head satisfies the Python-lint contract.
2. A contributor who edits `ruff.toml`.
3. A contributor or CI operator who runs `make lint`.

## Available material

I read `CONTRIBUTING.md`, `docs/testing.md`, `Makefile`, `ruff.toml`, `CHANGELOG.md`, the pull-request title and body, issue #307, and the Ruff-policy and lint-python sections of `test/test-shards.py` at head `54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20`.

## Maintainer perspective

Do I need to change anything? From the contributor guide and the current configuration, the intended contract is readable: guarded Python lint should stay quiet and cache-free, and each explicit ignore or exclusion needs a reason comment.

Can I tell from this? The pull-request body still cites a fast-tier receipt and a lint-and-test pass for `c2ba69f0d9c27a46d2a4d804bf9ad523c790715f`, and it records an earlier Baker Street READY for that older head. A maintainer who treats the description as current verification for `54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20` could assume this head already has those receipts. Later comments on the pull request record receipts for later heads, including `f8ddbd9e81448d8e84270e27bcfc8b8431a72421`, and a merge comment asking for a fresh receipt for `54fd3c1`. The description itself does not name the sealed head.

The merge-review instructions in `CONTRIBUTING.md` ask for successful complete `lint-and-test` for the current head. That is a merge-gate reading task, separate from whether the code implements the lint contract.

## Contributor editing `ruff.toml`

Do I need to change anything? If I add an ignore or exclusion, the guide tells me to add a comment such as `# F401: Imports register fixtures` or `# scripts/vendor: Third-party source`. If two settings share a subject, it tells me to qualify the comment. Per-file reasons, `select`, `include`, and `extend` are also named.

Can I tell from this? The examples are concrete. The checker diagnostic, as described by the fixtures, is of the form `ruff.toml needs a comment: # <label>: reason`, which tells me the missing label.

One ambiguity: the guide says each ignore or exclusion "carries a comment", and `ruff.toml` says a rule added to `ignore` "must carry its reason beside it." The examples do not say whether a reason elsewhere in the file is enough. A contributor who puts the required comment on a distant line would still be following the written examples if the comment text matches.

The current file has a reason for `line-length = 140` and a `scripts/vendor` exclusion comment in the documented form. A contributor can see those reasons without reading the checker.

## Operator running `make lint`

Do I need to change anything? `docs/testing.md` now names `ruff check --no-cache --quiet`. `CONTRIBUTING.md` still says `make lint` must pass with zero output, in the sentence about shellcheck and shfmt. After this change, a successful Python lint is intended to add no Ruff success text.

Can I tell from this? The testing note is specific about the flags. It does not say whether Ruff findings remain visible under `--quiet`. An operator who sees a failing lint still needs the findings. I cannot tell from the documentation alone whether `--quiet` hides those findings.

The missing-Ruff failure text is documented: the target fails naming Ruff, never skips, and never runs on the host.

## Cited observations

W-C-1: The contributor guide states the reason-comment forms a `ruff.toml` editor is expected to use. Assessment: SUPPORTED. Basis: SOURCE. Evidence: `CONTRIBUTING.md` line 5 at the sealed head.

W-C-2: The pull-request description cites verification for an earlier commit, not for the sealed head. Assessment: SUPPORTED. Basis: SOURCE. Evidence: pull-request body snapshot, SHA-256 `00c36c1ec869c4ebdcca90508c42c52a4a586a676d2244531af067362a703bea`.

W-C-3: A `ruff.toml` editor cannot tell from the guide whether a matching reason must sit beside the setting. Assessment: SUPPORTED as a documentation ambiguity. Basis: SOURCE. Evidence: `CONTRIBUTING.md` line 5; `ruff.toml` line 3.

W-F-1: The pull-request description presents verification for `c2ba69f0d9c27a46d2a4d804bf9ad523c790715f` without naming the sealed head. A maintainer could treat that citation as current for `54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20`. This is a reader observation, not a code-behaviour finding.

W-F-2: The guide does not say whether `--quiet` still prints Ruff findings. An operator cannot confirm from the docs that a failing lint remains diagnosable.

## Limits

This is a simulated reader assessment, not a usability study. I ran no probes in this phase. I did not inspect Ruff's `--quiet` behaviour here. I did not decide whether any observation requires a repair.
