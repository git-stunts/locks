<!-- case-input-sha256: 1d40661641a9195d8a301732ab4906ae9fa191704815c71f1367d7ebd0755df4 -->

# Case pr-534-9f61148-r2

Decision: CHANGES_REQUIRED.

## Case header

```json
{
  "acceptance_criteria": [
    "Bash applies the 10-second Git budget to snapshot reads during pre-launch verification and post-command cleanup, including batch reads and uncached path hashing.",
    "A verification read that exceeds the budget is terminated and reported as store-read naming the timeout, with with-failed reason verification and exit 125, and the command does not launch.",
    "A cleanup read that exceeds the budget is terminated and reported as store-read naming the timeout, with with-failed reason cleanup and exit 125.",
    "Inherited descriptors must not keep verification or cleanup waiting past the budget.",
    "The Rust preview uses the budgeted store for admission, reverification, renewal, and release, and bounded Git I/O returns at the deadline.",
    "A cancellation-pipe setup failure before Git starts is a known startup failure, not an uncertain publication.",
    "The merge of origin/main remains clean against the sealed head and preserves the budget behavior.",
    "The committed bin/git-locks matches the assembled library sources.",
    "The Baker Street verdict is READY before the head is merge-ready. Repository merge-gate items observed during this examination are recorded and do not replace that verdict."
  ],
  "audience": "Maintainers deciding merge readiness; operators of wrapper verification and cleanup; callers that parse lifecycle and publication errors.",
  "author_overlap": "none: reviewer did not author this pull request",
  "authorized_actions": "Inspect, write case records, file Baker Street evidence, post the case and formal review. Do not merge or push the subject branch.",
  "authorized_tools": "git, python3, gh, file reads.",
  "budget": "Triage: source inspection of the delta, touched contracts, callers, tests, and prior findings. Stop when the scoped decision is supported.",
  "capabilities": {
    "bounded_execution": "available",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: subagent must not spawn additional subagents",
    "remote_operations": "gh authenticated",
    "separate_worktrees": "available"
  },
  "case_id": "pr-534-9f61148-r2",
  "evidence_locations": [
    "review worktree at the sealed head",
    "case store seal directory",
    "prior case pr-534-86fd04f-r1",
    "https://github.com/git-stunts/locks/pull/534",
    "https://github.com/git-stunts/locks/issues/532",
    "https://github.com/git-stunts/locks/issues/533"
  ],
  "exclusions": "Merge authorization. Suites are not executed in this triage. Material not changed by the delta and not needed to recheck prior findings or touched contracts is not re-examined as a full review.",
  "execution": "Triage source inspection only. Direct host suite execution is not used.",
  "phase": "decision-check",
  "plain": true,
  "prior_case": {
    "case_id": "pr-534-86fd04f-r1",
    "reviewed_head": "86fd04f446354b5bf7619bdf4c754b66b6dbb274"
  },
  "requested_decision": "Merge readiness of the current head 9f61148729a9e44787de4711cbd2270f1c01ea6c. The Baker Street verdict is one merge-gate requirement. Merge authorization is excluded.",
  "review_basis": {
    "from_head": "86fd04f446354b5bf7619bdf4c754b66b6dbb274",
    "method": "DELTA_ANCESTOR",
    "to_head": "9f61148729a9e44787de4711cbd2270f1c01ea6c"
  },
  "review_series": "github:git-stunts/locks/pull/534",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 2,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR from 86fd04f446354b5bf7619bdf4c754b66b6dbb274 to 9f61148729a9e44787de4711cbd2270f1c01ea6c. Examine the changed hunk, touched contracts, callers, and tests, and every prior finding not WITHDRAWN.",
  "sealed_basis": {
    "base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "branch": "fix/533-wrapper-read-budgets",
    "dirty_inputs": "At seal, untracked .graft/logs/mcp-runtime.ndjson sha256 2d2d0608a32858eb106597f9749f3fa9b3f85e6f3aa079ee9145c8329e5520f8. During examination, uncommitted edits appeared and were not attributed to HEAD: crates/git-locks-core/src/git.rs sha256 254d55679509d29e1b0c83cd0a3632eccdc665d946ea8e5648f96097bf199f0f; crates/git-locks-core/src/git/bounded_tests.rs sha256 90f8d523d819ae8fb81104fbeb27f3a42d622c2a8f556dad8775272a93f69c1e; crates/git-locks-core/src/unix/pipe.rs sha256 de9db20384425aba10c72e862e251fcb3eac8e131bc95f9cf6d7d591fa7e11fd. Claims about the sealed head use committed blobs.",
    "head": "9f61148729a9e44787de4711cbd2270f1c01ea6c",
    "merge_base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "parents": "86fd04f446354b5bf7619bdf4c754b66b6dbb274",
    "pr_body_sha256": "ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1",
    "pr_title": "Bound Git reads during Bash and Rust wrapper verification and cleanup",
    "repository": "github.com/git-stunts/locks",
    "tree": "0dcbf4dca413268c82d057c1613aa6090cec328c",
    "worktree": "locks-wt-534 at the sealed head"
  },
  "separation": "Triage Holmes pass in the front-office context. Fresh contexts unavailable. Front office did not author the target. Sequential pass has seen prior findings.",
  "target": "git-stunts/locks PR #534, branch fix/533-wrapper-read-budgets, sealed head 9f61148729a9e44787de4711cbd2270f1c01ea6c against origin/main 6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
  "tier": "triage",
  "timestamp": "2026-12-12T07:10:03Z",
  "write_directory": "case store for pr-534-9f61148"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 1
- MODERATE: 0
- LOW: 1
- INFORMATIONAL: 1
- UNKNOWN: 0

## Why READY is withheld

```json
[
  "F-1"
]
```

## Findings

```json
[
  {
    "basis": [
      "SOURCE",
      "INFERENCE"
    ],
    "decision_relevance": "The reservation lifecycle requires every Git invocation on verification and cleanup to have a 10-second budget, and inherited descriptors must not keep those paths waiting past that budget. An open HIGH finding prevents READY and therefore prevents merge readiness.",
    "disposition": "REQUIRED_REPAIR",
    "id": "F-1",
    "impact": "A batch or hash input write can block when the pipe has some free space but not enough for the requested bytes. If a reader remains open and stops consuming, deadline cancellation does not wake the writer. Verification or cleanup can then wait past the 10-second budget and fail to report the timeout.",
    "mechanism": "Bounded Rust stdin writes wait for POLLOUT, then perform a blocking write of up to 512 bytes. Cancellation wakes poll and does not interrupt a blocked write. After the deadline, the runner joins the writer, so a remaining reader can keep the call from returning.",
    "origin": "INTRODUCED",
    "prevalence": "The hang requires a write that blocks after POLLOUT and a reader that remains open. Prevalence was not measured. Severity follows the impact if triggered.",
    "severity": "HIGH",
    "sources": [
      "repo:crates/git-locks-core/src/git.rs#L327-L336@9f61148729a9e44787de4711cbd2270f1c01ea6c",
      "repo:crates/git-locks-core/src/git.rs#L471-L492@9f61148729a9e44787de4711cbd2270f1c01ea6c",
      "repo:crates/git-locks-core/src/unix/pipe.rs#L6-L41@9f61148729a9e44787de4711cbd2270f1c01ea6c",
      "seal/pipe-rules.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "The omission does not change runtime behavior. It does not prevent the scoped decision by itself.",
    "disposition": "FOLLOW_UP",
    "id": "F-2",
    "impact": "A changelog reader sees the Bash budget and does not see the Rust preview change. The implemented behavior is present in both clients.",
    "mechanism": "The Unreleased changelog entry names only the Bash wrapper, while the change also bounds Rust preview verification and cleanup reads.",
    "severity": "LOW",
    "sources": [
      "repo:CHANGELOG.md#L7@9f61148729a9e44787de4711cbd2270f1c01ea6c",
      "repo:crates/git-locks-core/src/bin/git-locks-preview/with.rs#L84-L165@9f61148729a9e44787de4711cbd2270f1c01ea6c"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "Receipt currency is outside the Baker Street verdict. The stale citation does not change the sealed behavior.",
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "impact": "A reader of the body sees receipts for earlier heads. This examination covers the sealed head directly.",
    "mechanism": "The pull request body cites verification for earlier heads, not the sealed head.",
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
    "claim": "Bash verification and cleanup snapshot reads, including batch reads and uncached path hashing, run under the 10-second Git budget.",
    "id": "C-1"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "A Bash verification timeout maps to store-read, with-failed reason verification, and exit 125, and the command does not launch.",
    "id": "C-2"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "A Bash cleanup timeout maps to store-read, with-failed reason cleanup, and exit 125.",
    "id": "C-3"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Bash budgeted snapshot capture and input staging avoid waiting on inherited pipe descriptors.",
    "id": "C-4"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The Rust preview uses one budgeted source for admission, reverification, renewal, and release.",
    "id": "C-5"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Bounded Rust output workers return at the deadline when a writer remains on stdout or stderr.",
    "id": "C-6"
  },
  {
    "assessment": "REFUTED",
    "claim": "Bounded Rust stdin writes return at the deadline even when a reader remains open.",
    "id": "C-7"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The sealed head merges cleanly with origin/main and keeps the budget behavior.",
    "id": "C-8"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The committed bin/git-locks matches the assembled library sources.",
    "id": "C-9"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "A cancellation-pipe setup failure before Git starts is reported as Bounded::Spawn.",
    "id": "C-10"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Publication treats a pre-spawn cancellation-pipe failure as a known startup failure rather than Publication::Uncertain.",
    "id": "C-11"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Failures after Git starts remain Bounded::Io or Bounded::Deadline.",
    "id": "C-12"
  },
  {
    "assessment": "REFUTED",
    "claim": "Prior finding F-1 is repaired at this head.",
    "id": "C-13"
  }
]
```

## Path to READY

```json
[
  "F-1"
]
```

## Batched follow-ups

```json
[
  "F-2",
  "F-3"
]
```

## Probe triage

```json
[
  {
    "disposition": "ARCHIVE",
    "id": "P-1",
    "rationale": "Triage performed source inspection only. No probe was executed. A later regression should retain a stdin reader outside the process group, advance the deadline while a write can block, and require the bounded call to return."
  }
]
```

## Coverage matrix

```json
[
  {
    "detail": "Deadline polling, cancellation, and stdin writes were inspected in source. Runtime outcome pairs, remaining budget near expiry, and a retained stdin reader were not executed. This is a coverage limit. The stdin cancellation gap is established by source.",
    "row": "Polling or retry loops",
    "status": "NOT_EXERCISED"
  },
  {
    "detail": "The change does not decide acceptance from a saved receipt.",
    "row": "Saved positive evidence",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection covered GIT_ADMISSION_BUDGET selection, the budgeted Rust source, pipe_ready cancellation, and the Spawn versus Io classification of a pre-spawn pipe failure. Runtime disagreement cases were not executed.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "detail": "The change adds no recovery command. Lifecycle and publication error mapping was inspected in source.",
    "row": "CLI and recovery commands",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection, assembled-binary comparison, and git diff --check against origin/main were performed. Host lint and suites were not run.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
[
  "Review basis is DELTA_ANCESTOR from 86fd04f446354b5bf7619bdf4c754b66b6dbb274 to 9f61148729a9e44787de4711cbd2270f1c01ea6c. The prior head is the parent of the sealed head.",
  "Tier is triage because the requested decision is merge readiness of a one-line delta plus recheck of prior findings, answerable by source inspection. The user requested Holmes sequential triage only.",
  "Repository preferences file .bakerstreetrc was absent at the subject worktree root. prepare_header applied ordinary defaults plus explicit --plain and --tier triage.",
  "Watson, Moriarty, recall, and probe triage were not performed.",
  "Fresh blind code pass was not performed. The delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable. That coverage limit stays visible.",
  "The delta maps cancellation-pipe setup failure to Bounded::Spawn, matching capture_output. Publication then reports a known startup failure rather than Publication::Uncertain. That change does not repair F-1.",
  "R-1 repairs F-1: make bounded stdin writes unable to block past cancellation, for example by writing without blocking and retrying through the cancellable poll, and join the writer only after it can finish. Add a regression that retains a stdin reader outside the process group and requires the bounded call to return at the deadline.",
  "Path to READY: complete R-1 for F-1. F-2 and F-3 are follow-ups below HIGH severity.",
  "The head is not merge-ready. F-1 remains an open HIGH required repair. Observed merge-gate items also remain: lint-and-test for this head was in progress; hosted-fast for this head was in progress; the Footprint comment still names 86fd04f446354b5bf7619bdf4c754b66b6dbb274; the F-1 review thread remains unresolved; CodeRabbit CHANGES_REQUESTED remains.",
  "Uncommitted edits to git.rs, pipe.rs, and bounded_tests.rs appeared during examination. They are not part of head 9f61148729a9e44787de4711cbd2270f1c01ea6c and were not treated as a repair of F-1. A later commit of that work needs its own examination.",
  "Suites and the Rust preview were not executed in this case.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
