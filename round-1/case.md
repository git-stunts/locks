<!-- case-input-sha256: 761698679ba61790c834ea4e68107615623933f7e0bf99e8f82ee010f472844b -->

# Case locks-pr-512-54fd3c1-r1

Decision: READY.

## Case header

```json
{
  "acceptance_criteria": [
    "lint-python runs the guarded ruff check quietly and without writing a Ruff cache, while still failing when Ruff is missing or reports findings.",
    "Each explicit Ruff rule ignore or path exclusion in ruff.toml needs a documented reason; configuration changes that weaken coverage need a documented reason.",
    "The merge of origin/main keeps both this PR's Ruff policy fixtures and main's host shell-lint version and SC2015 checks.",
    "Issue #307 outcome: the pinned ruff check gate stays honest and quiet; line-length = 140 gets a reason or is dropped."
  ],
  "audience": "Maintainers deciding the Baker Street merge-gate requirement; contributors who edit ruff.toml or run make lint.",
  "authorized_actions": "Inspect, probe, write case records, file Baker Street evidence, post the case and formal review. Do not merge or push the subject branch.",
  "authorized_tools": "git, python3.12/python3.13, gh, file reads, isolated function probes.",
  "budget": "Focused review: source inspection, isolated policy probes, bounded Ruff observation.",
  "capabilities": {
    "bounded_execution": "available",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: subagent must not spawn additional subagents",
    "remote_operations": "gh authenticated",
    "separate_worktrees": "available"
  },
  "case_id": "locks-pr-512-54fd3c1-r1",
  "evidence_locations": [
    "review-worktree",
    "case-store/seal",
    "https://github.com/git-stunts/locks/pull/512"
  ],
  "exclusions": "Repository merge-gate items other than the Baker Street verdict: CI completion, unresolved threads, footprint currency, and fast-tier receipt for the head. Production Bash lock behaviour.",
  "execution": "Policy-function probes on the host with Python 3.13. Full test-shards.py and make lint were not run on the host.",
  "phase": "decision-check",
  "plain": true,
  "prior_case": "NONE",
  "requested_decision": "Whether the sealed head of PR #512 meets the Baker Street acceptance criteria for keeping guarded Python lint quiet and cache-free, and for requiring documented reasons on Ruff exclusions and ignored rules. This is the Baker Street verdict only, not the repository merge gate.",
  "review_basis": "FULL",
  "review_series": "github:git-stunts/locks/pull/512",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 1,
  "scope": "Guarded Python lint quiet and cache-free behaviour; Ruff exclusions and ignored rules requiring documented reasons; merge of origin/main that kept both this PR's Ruff policy fixtures and main's host shell-lint version and SC2015 checks in test/test-shards.py.",
  "sealed_basis": {
    "base": "d581161472fba49fb803bf9f4ec1f41802cecc4b",
    "branch": "fix/307-quiet-python-lint",
    "dirty_inputs": "none in the review worktree",
    "head": "54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
    "merge_base": "d581161472fba49fb803bf9f4ec1f41802cecc4b",
    "pr_body_sha256": "00c36c1ec869c4ebdcca90508c42c52a4a586a676d2244531af067362a703bea",
    "pr_title": "Keep the guarded Python lint quiet and check its exclusions",
    "repository": "github.com/git-stunts/locks",
    "worktree": "detached review worktree at the sealed head"
  },
  "separation": "Labeled sequential passes. Watson first. Prior exposure disclosed. Front office did not author the target.",
  "target": "git-stunts/locks PR #512, branch fix/307-quiet-python-lint, sealed head 54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20 against origin/main d581161472fba49fb803bf9f4ec1f41802cecc4b",
  "tier": "focused",
  "timestamp": "2026-12-12T05:39:14Z",
  "write_directory": "case-store"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 0
- MODERATE: 0
- LOW: 5
- INFORMATIONAL: 2
- UNKNOWN: 0

## Why READY is withheld

```json
[]
```

## Findings

```json
[
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-1",
    "mechanism": "A nested ruff.toml can ignore rules for files in that directory without a root reason comment.",
    "notes": "Current tree tracks only root ruff.toml. The stated guard is that file. Residual path, not a current contract violation.",
    "severity": "LOW",
    "sources": [
      "repo:test/test-shards.py#L397-L456@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-nested-config.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-2",
    "mechanism": "Inline and file-level noqa suppressions are not checked for the documented reason suffix.",
    "notes": "The noqa-reason rule predates this change. Current tracked noqa lines include the documented separator.",
    "severity": "LOW",
    "sources": [
      "repo:CONTRIBUTING.md#L5@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-noqa.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "mechanism": "After extend carries a reason for the key, ignores in the extended file are not checked.",
    "notes": "The contributor guide requires the extend key itself to name that key in its reason comment.",
    "severity": "LOW",
    "sources": [
      "repo:CONTRIBUTING.md#L5@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-extend.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-4",
    "mechanism": "Ruff's default gitignore handling can exclude Python files from lint without a ruff.toml reason.",
    "notes": "The stated guard is ruff.toml exclusions. Current gitignore does not hide tracked Python sources.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/ruff-gitignore.txt",
      "repo:.gitignore@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-5",
    "mechanism": "A root .ruff.toml can configure ignores while the checker reads only ruff.toml.",
    "notes": "No .ruff.toml is tracked at this head.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/ruff-hidden-config.txt",
      "repo:test/test-shards.py#L484@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-6",
    "mechanism": "A matching reason comment anywhere in ruff.toml satisfies the checker.",
    "notes": "The reason is still present in the file. No adverse consequence requiring repair.",
    "severity": "INFORMATIONAL",
    "sources": [
      "evidence/holmes/probe-policy-results.json"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-7",
    "mechanism": "The pull-request description cites verification for an earlier head.",
    "notes": "This decision examines the sealed code. Receipt currency is a separate merge-gate item.",
    "severity": "INFORMATIONAL",
    "sources": [
      "seal/pr-body.txt"
    ],
    "status": "CONFIRMED"
  }
]
```

## Rulings

```json
[
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-1",
    "notes": "Dry-run printed the recipe. Fixture source pins the same command.",
    "proposition": "lint-python invokes the guarded ruff check with --no-cache --quiet and preserves failure behaviour."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-2",
    "proposition": "The root ruff.toml policy checker requires documented reasons for explicit ignores, exclusions, and named selection overrides."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE"
    ],
    "id": "C-3",
    "proposition": "The merge kept both the Ruff policy fixtures and main's host shell-lint version and SC2015 checks."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE"
    ],
    "id": "C-4",
    "proposition": "line-length = 140 has a documented reason."
  }
]
```

## Path to READY

```json
[]
```

## Batched follow-ups

```json
[
  "F-1",
  "F-2",
  "F-3",
  "F-4",
  "F-5",
  "F-6",
  "F-7"
]
```

## Probe triage

```json
[
  {
    "disposition": "ARCHIVE",
    "id": "P-1",
    "originating": "Holmes fixture replay and policy probes",
    "rationale": "Maintained fixtures already express the root ruff.toml contract."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-2",
    "originating": "M-A-1 and M-A-2",
    "rationale": "A maintained test already checks the quiet and cache-free argument list."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "originating": "M-A-4 through M-A-7 and M-A-9",
    "rationale": "Residual paths outside the current root-ruff.toml guard."
  }
]
```

## Coverage matrix

```json
[
  {
    "reason": "The change is lint invocation and configuration checking, with no polling or retry loop.",
    "row": "Polling or retry loops",
    "status": "INAPPLICABLE"
  },
  {
    "reason": "The change does not save receipts or readiness evidence.",
    "row": "Saved positive evidence",
    "status": "INAPPLICABLE"
  },
  {
    "reason": "The change does not decide identity or readiness.",
    "row": "Identity, switch, or readiness decisions",
    "status": "INAPPLICABLE"
  },
  {
    "reason": "The change does not generate recovery commands.",
    "row": "CLI and recovery commands",
    "status": "INAPPLICABLE"
  },
  {
    "reason": "Read CONTRIBUTING.md, AGENTS.md, and docs/testing.md. Inspected lint-python, lint-container, and the policy checker. CI lint-container success for this head is REPORTED.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
"Draft for sequential self-check. Fresh blind pass is not required: this is the first examination of the sealed head, with no later material revision reviewed only by finding-aware investigators."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
