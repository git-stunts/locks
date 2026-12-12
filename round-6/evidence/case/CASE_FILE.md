<!-- case-input-sha256: 699c8d4f9c40375cafb911e5f4a804f596631a501d55d7ac55c90eae4661f260 -->

# Case pr-534-1c3d79e-r4

Decision: READY.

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
    "The crate lint gate accepts the stdin-retain fixture PID conversion.",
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
  "case_id": "pr-534-1c3d79e-r4",
  "evidence_locations": [
    "review worktree at the sealed head",
    "case store seal directory",
    "prior case pr-534-cc8bff8-r3",
    "https://github.com/git-stunts/locks/pull/534",
    "https://github.com/git-stunts/locks/issues/532",
    "https://github.com/git-stunts/locks/issues/533"
  ],
  "exclusions": "Merge authorization. Suites are not executed in this triage. Material not changed by the delta and not needed to recheck prior findings or touched contracts is not re-examined as a full review; that is a coverage limit.",
  "execution": "Triage source inspection only. Direct host suite execution is not used. Needed experiments remain unresolved work if inspection cannot support the decision.",
  "phase": "decision-check",
  "plain": true,
  "prior_case": {
    "case_id": "pr-534-cc8bff8-r3",
    "reviewed_head": "cc8bff800905d5bf02d45ae4859580c5d549caeb"
  },
  "requested_decision": "Merge readiness of the current head 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50. The Baker Street verdict is one merge-gate requirement. Merge authorization is excluded.",
  "review_basis": {
    "from_head": "cc8bff800905d5bf02d45ae4859580c5d549caeb",
    "method": "DELTA_ANCESTOR",
    "to_head": "1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50"
  },
  "review_series": "github:git-stunts/locks/pull/534",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 4,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR from cc8bff800905d5bf02d45ae4859580c5d549caeb to 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50. Examine the changed hunk in crates/git-locks-core/src/git/bounded_tests.rs, the contracts, callers, and tests it touches, and every prior finding not WITHDRAWN, including repaired findings, at the candidate. Recheck the withdrawn F-1 repair and the F-4 clippy repair at the candidate. Recheck prior acceptance claims that the delta or remaining open findings can affect.",
  "sealed_basis": {
    "base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "branch": "fix/533-wrapper-read-budgets",
    "dirty_inputs": "untracked .graft/logs/mcp-runtime.ndjson sha256 4b00b0da28528644cc4b1d2ecfe66f7e4cb7fe4ff454f84070cb393b7ede75b1, not attributed to HEAD",
    "head": "1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
    "merge_base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "parents": "cc8bff800905d5bf02d45ae4859580c5d549caeb",
    "pr_body_sha256": "ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1",
    "pr_title": "Bound Git reads during Bash and Rust wrapper verification and cleanup",
    "repository": "github.com/git-stunts/locks",
    "tree": "f6d3eb659c16f0bee466aff2ca6bdf9362a89608",
    "worktree": "locks-wt-534 at the sealed head"
  },
  "separation": "Triage Holmes pass in the front-office context. Fresh contexts unavailable. Front office did not author the target. Sequential pass has seen prior findings.",
  "target": "git-stunts/locks PR #534, branch fix/533-wrapper-read-budgets, sealed head 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50 against origin/main 6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
  "tier": "triage",
  "timestamp": "2026-12-12T07:15:30Z",
  "write_directory": "case store for pr-534-1c3d79e"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 1
- MODERATE: 1
- LOW: 2
- INFORMATIONAL: 1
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
      "SOURCE",
      "INFERENCE",
      "REPORTED"
    ],
    "decision_relevance": "Withdrawn after the retained source-checked repair of the stdin cancellation gap. It does not remain an open obligation at this head.",
    "disposition": "ACCEPTED",
    "id": "F-1",
    "impact": "A nonblocking write returns WouldBlock or a partial count instead of waiting for free space. Cancellation can wake the writer, and the deadline path can join it.",
    "mechanism": "The earlier blocking stdin write after POLLOUT remains repaired: bounded writes set the pipe nonblocking and retry WouldBlock through the cancellable poll.",
    "origin": "INTRODUCED",
    "prevalence": "The earlier hang required a write that blocked after POLLOUT and a reader that remained open. That mechanism is absent at this head.",
    "severity": "HIGH",
    "sources": [
      "repo:crates/git-locks-core/src/git.rs#L471-L496@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:crates/git-locks-core/src/unix/pipe.rs#L6-L21@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L180-L264@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "seal/rust-core-job.stripped.log sha256 47ce04a740cd4b9595cc313aeae5b1a21d1d65066fd3bacd4c7e996111d8b8c0"
    ],
    "status": "WITHDRAWN"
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
      "repo:CHANGELOG.md#L7@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:crates/git-locks-core/src/bin/git-locks-preview/with.rs#L84-L165@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50"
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
      "seal/pr-body.txt sha256 ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "REPORTED"
    ],
    "decision_relevance": "Withdrawn after the source-checked conversion repair and the reported rust-core success. It does not remain an open obligation at this head.",
    "disposition": "ACCEPTED",
    "id": "F-4",
    "impact": "The crate lint gate can compile the lib tests. The new regression ran in rust-core and was reported ok.",
    "mechanism": "The earlier wrapping cast of the fixture process ID is repaired: the regression now converts the PID with i32::try_from, and rust-core completed Clippy and the crate tests.",
    "origin": "INTRODUCED",
    "prevalence": "The earlier failure occurred on rust-core runs of the parent head. That wrapping cast is absent at this head.",
    "severity": "MODERATE",
    "sources": [
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L230@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:Cargo.toml#L11-L18@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "seal/rust-core-job.stripped.log sha256 47ce04a740cd4b9595cc313aeae5b1a21d1d65066fd3bacd4c7e996111d8b8c0"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "The departure does not by itself lose the timeout guarantee. It does not prevent the scoped decision by itself.",
    "disposition": "FOLLOW_UP",
    "id": "F-5",
    "impact": "The test uses real elapsed time rather than a controlled clock. Existing bounded tests already call Instant::now. The clock lint scans test/, not this module.",
    "mechanism": "The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound.",
    "severity": "LOW",
    "sources": [
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L186-L263@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:CONTRIBUTING.md#L6@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50"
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
    "assessment": "SUPPORTED",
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
    "assessment": "SUPPORTED",
    "claim": "Prior finding F-1 remains repaired at this head.",
    "id": "C-13"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The added regression compiles under the crate lint gate used by rust-core.",
    "id": "C-14"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The regression deadline_returns_while_external_stdin_reader_retains_the_pipe passes at this head.",
    "id": "C-15"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Prior finding F-4 is repaired at this head.",
    "id": "C-16"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The crate lint gate accepts the stdin-retain fixture PID conversion.",
    "id": "C-17"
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
  "F-2",
  "F-3",
  "F-5"
]
```

## Probe triage

```json
[
  {
    "disposition": "PROMOTE",
    "id": "P-1",
    "rationale": "The maintained regression deadline_returns_while_external_stdin_reader_retains_the_pipe expresses the retained-reader deadline contract. It is present in source. CI rust-core reported it ok on this head. Mutation calibration was not performed."
  }
]
```

## Coverage matrix

```json
[
  {
    "detail": "Deadline polling, cancellation, nonblocking stdin writes, and WouldBlock retry were inspected in source. CI rust-core reported the retained-reader regression ok. Runtime outcome pairs near expiry were not executed in this case. Local non-execution remains a coverage limit. The attempt required for the retained-reader deadline return was made by rust-core and observed as REPORTED.",
    "row": "Polling or retry loops",
    "status": "EXERCISED"
  },
  {
    "detail": "The change does not decide acceptance from a saved receipt.",
    "row": "Saved positive evidence",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection covered GIT_ADMISSION_BUDGET selection, the budgeted Rust source, pipe_ready cancellation, nonblocking stdin writes, and the Spawn versus Io classification of a pre-spawn pipe failure. Runtime disagreement cases were not executed.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "detail": "The change adds no recovery command. Lifecycle and publication error mapping was inspected in source.",
    "row": "CLI and recovery commands",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection, assembled-binary comparison, git diff --check against origin/main, and the reported rust-core success were examined. Host lint and suites were not run in this case.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
[
  "Review basis is DELTA_ANCESTOR from cc8bff800905d5bf02d45ae4859580c5d549caeb to 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50. The prior head is the parent of the sealed head.",
  "The delta is one line: bounded_tests.rs fixture pid decode now uses i32::try_from to satisfy clippy::cast_possible_wrap. The F-1 nonblocking stdin fix remains.",
  "Tier is triage because the requested decision is merge readiness of a bounded stdin-write repair plus a one-line lint repair, answerable by source inspection and the reported rust-core result. The user requested Holmes sequential triage only.",
  "Round 4 exceeds the default round budget of 2. The prior case pr-534-cc8bff8-r3 had F-1 WITHDRAWN and no open CRITICAL or HIGH finding. The parent request explicitly authorized examination of this head. The round continues for that reason.",
  "Repository preferences file .bakerstreetrc was absent at the subject worktree root. prepare_header applied ordinary defaults plus explicit --plain and --tier triage.",
  "Watson, Moriarty, recall, and probe triage were not performed.",
  "Fresh blind code pass was not performed. The delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable. That coverage limit stays visible.",
  "F-1 remains withdrawn after the retained nonblocking write repair. The prior Bounded::Spawn cancellation-pipe mapping remains.",
  "F-4 is withdrawn after the fixture PID conversion repair. rust-core succeeded, and the retained-reader regression was reported ok.",
  "F-2, F-3, and F-5 are follow-ups below HIGH severity. They do not prevent READY.",
  "The Baker Street verdict for this head is READY. The head is not merge-ready while repository merge-gate items remain incomplete. At the later observation, lint-and-test had not completed, several bash-compatibility and linux-parity jobs remained pending, and GitHub mergeStateStatus remained BLOCKED. Hosted-fast for this head passed. The Footprint comment names this head. Review threads were resolved at inspection. CodeRabbit review 6311573586 was DISMISSED at the later check.",
  "Suites and the Rust preview were not executed in this case.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
