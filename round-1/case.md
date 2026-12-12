<!-- case-input-sha256: 8319016bb3cdaebd0f8742bea699160bb755997b315795a32caad2d9282a2f9f -->

# Case pr-534-86fd04f-r1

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
    "The merge of origin/main preserves the budget behavior and the integrated main changes.",
    "The committed bin/git-locks matches the assembled library sources."
  ],
  "audience": "Maintainers deciding the Baker Street merge-gate requirement; operators of wrapper verification and cleanup; callers that parse lifecycle errors.",
  "author_overlap": "none: reviewer did not author this pull request",
  "authorized_actions": "Inspect, write case records, file Baker Street evidence, post the case and formal review. Do not merge or push the subject branch.",
  "authorized_tools": "git, python3, gh, file reads.",
  "budget": "Triage: source inspection of the pull request change, touched contracts, and merge integration. Stop when the scoped decision is supported.",
  "capabilities": {
    "bounded_execution": "available",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: subagent must not spawn additional subagents",
    "remote_operations": "gh authenticated",
    "separate_worktrees": "available"
  },
  "case_id": "pr-534-86fd04f-r1",
  "evidence_locations": [
    "review worktree at the sealed head",
    "case store seal directory",
    "https://github.com/git-stunts/locks/pull/534",
    "https://github.com/git-stunts/locks/issues/532",
    "https://github.com/git-stunts/locks/issues/533"
  ],
  "exclusions": "Repository merge-gate items other than the Baker Street verdict: CI completion, unresolved threads, footprint currency, and fast-tier receipt for the head. Merge authorization. Suites are not executed in this triage.",
  "execution": "Triage source inspection only. Direct host suite execution is not used.",
  "phase": "decision-check",
  "plain": true,
  "prior_case": "NONE",
  "requested_decision": "Whether the sealed head of PR #534 is READY under the Baker Street gate. This is the Baker Street verdict only, not the repository merge gate and not merge authorization.",
  "review_basis": "FULL",
  "review_series": "github:git-stunts/locks/pull/534",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 1,
  "round_budget": 2,
  "scope": "FULL review of the pull request change against origin/main, plus merge integration of origin/main including #452. No local prior case exists for ab53ad47ccfeaa60694266fa30f258b9ccebbf14, so DELTA_ANCESTOR is not used.",
  "sealed_basis": {
    "base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "branch": "fix/533-wrapper-read-budgets",
    "dirty_inputs": "untracked .graft/logs/mcp-runtime.ndjson sha256 960609c0559cb6a7ce46376cdc94cf406714cf15dd12e851b53a07209b0c4de5, not attributed to HEAD",
    "head": "86fd04f446354b5bf7619bdf4c754b66b6dbb274",
    "merge_base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "parents": "ab53ad47ccfeaa60694266fa30f258b9ccebbf14 6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "pr_body_sha256": "ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1",
    "pr_title": "Bound Git reads during Bash and Rust wrapper verification and cleanup",
    "prior_tip": "ab53ad47ccfeaa60694266fa30f258b9ccebbf14",
    "repository": "github.com/git-stunts/locks",
    "worktree": "locks-wt-534 at the sealed head"
  },
  "separation": "Triage Holmes pass in the front-office context. Fresh contexts unavailable. Front office did not author the target.",
  "target": "git-stunts/locks PR #534, branch fix/533-wrapper-read-budgets, sealed head 86fd04f446354b5bf7619bdf4c754b66b6dbb274 against origin/main 6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
  "tier": "triage",
  "timestamp": "2026-12-12T07:05:12Z",
  "write_directory": "case store for pr-534-86fd04f"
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
    "decision_relevance": "The reservation lifecycle requires every Git invocation on verification and cleanup to have a 10-second budget, and inherited descriptors must not keep those paths waiting past that budget. An open HIGH finding prevents READY.",
    "disposition": "REQUIRED_REPAIR",
    "id": "F-1",
    "impact": "A batch or hash input write can block when the pipe has some free space but not enough for the requested bytes. If a reader remains open and stops consuming, deadline cancellation does not wake the writer. Verification or cleanup can then wait past the 10-second budget and fail to report the timeout.",
    "mechanism": "Bounded Rust stdin writes wait for POLLOUT, then perform a blocking write of up to 512 bytes. Cancellation wakes poll and does not interrupt a blocked write. After the deadline, the runner joins the writer, so a remaining reader can keep the call from returning.",
    "origin": "INTRODUCED",
    "prevalence": "The hang requires a write that blocks after POLLOUT and a reader that remains open. Prevalence was not measured. Severity follows the impact if triggered.",
    "severity": "HIGH",
    "sources": [
      "repo:crates/git-locks-core/src/git.rs#L327-L336@86fd04f446354b5bf7619bdf4c754b66b6dbb274",
      "repo:crates/git-locks-core/src/git.rs#L471-L492@86fd04f446354b5bf7619bdf4c754b66b6dbb274",
      "repo:crates/git-locks-core/src/unix/pipe.rs#L6-L41@86fd04f446354b5bf7619bdf4c754b66b6dbb274",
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
      "repo:CHANGELOG.md#L7@86fd04f446354b5bf7619bdf4c754b66b6dbb274",
      "repo:crates/git-locks-core/src/bin/git-locks-preview/with.rs#L84-L165@86fd04f446354b5bf7619bdf4c754b66b6dbb274"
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
    "claim": "The merge of origin/main preserves the budget behavior and the integrated main changes.",
    "id": "C-8"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The committed bin/git-locks matches the assembled library sources.",
    "id": "C-9"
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
    "detail": "Source inspection covered GIT_ADMISSION_BUDGET selection, the budgeted Rust source, and pipe_ready cancellation. Runtime disagreement cases were not executed.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "detail": "The change adds no recovery command. Lifecycle error mapping was inspected in source.",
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
  "Review basis is FULL because no local prior case exists for ab53ad47ccfeaa60694266fa30f258b9ccebbf14.",
  "Tier is triage because the requested decision is merge readiness answerable by source inspection of a bounded change, with the stdin cancellation defect established from source.",
  "Repository preferences file .bakerstreetrc was absent at the subject worktree root. prepare_header applied ordinary defaults plus explicit --plain and --tier triage.",
  "Watson, Moriarty, recall, and probe triage were not performed.",
  "Fresh blind code pass was not performed. Earlier reviews of this change exist as pull request comments. A fresh context was unavailable. That coverage limit stays visible.",
  "R-1 repairs F-1: make bounded stdin writes unable to block past cancellation, for example by writing without blocking and retrying through the cancellable poll, and join the writer only after it can finish. Add a regression that retains a stdin reader outside the process group and requires the bounded call to return at the deadline.",
  "Path to READY: complete R-1 for F-1. F-2 and F-3 are follow-ups below HIGH severity.",
  "Suites and the Rust preview were not executed in this case.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
