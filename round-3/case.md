<!-- case-input-sha256: 00a4b67dc98a68263d5ce4a39a6661802df051fd8349520ad428a474b60b7766 -->

# Case pr-534-1c3d79e-r3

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
  "case_id": "pr-534-1c3d79e-r3",
  "evidence_locations": [
    "~/git/locks-wt-534",
    "~/.grok/baker-street/pr-534-9f61148/successor-1c3d79e/seal",
    "~/.grok/baker-street/pr-534-9f61148",
    "~/.grok/baker-street/pr-534-86fd04f",
    "https://github.com/git-stunts/locks/pull/534",
    "https://github.com/git-stunts/locks/issues/532",
    "https://github.com/git-stunts/locks/issues/533"
  ],
  "exclusions": "Merge authorization. Suites are not executed in this triage. Material not changed by the delta and not needed to recheck prior findings or touched contracts is not re-examined as a full review.",
  "execution": "Triage source inspection only. Direct host suite execution is not used. Needed experiments remain unresolved work if inspection cannot support the decision.",
  "phase": "issue",
  "plain": true,
  "prior_case": {
    "case_id": "pr-534-9f61148-r2",
    "reviewed_head": "9f61148729a9e44787de4711cbd2270f1c01ea6c"
  },
  "requested_decision": "Merge readiness of the current head after identity advance from 9f61148729a9e44787de4711cbd2270f1c01ea6c. The Baker Street verdict is one merge-gate requirement. Merge authorization is excluded.",
  "review_basis": {
    "from_head": "9f61148729a9e44787de4711cbd2270f1c01ea6c",
    "method": "DELTA_ANCESTOR",
    "to_head": "1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50"
  },
  "review_series": "github:git-stunts/locks/pull/534",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 3,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR from 9f61148729a9e44787de4711cbd2270f1c01ea6c to 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50. Examine the changed hunks, the contracts, callers, and tests they touch, and every prior finding not WITHDRAWN, including repaired findings, at the candidate.",
  "sealed_basis": {
    "base": "6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b",
    "branch": "fix/533-wrapper-read-budgets",
    "dirty_inputs": "untracked .graft/logs/mcp-runtime.ndjson, not attributed to HEAD. Worktree files match the sealed blobs for git.rs, bounded_tests.rs, and pipe.rs.",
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
  "timestamp": "2026-12-12T07:16:05Z",
  "write_directory": "~/.grok/baker-street/pr-534-9f61148/successor-1c3d79e"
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
      "REPORTED",
      "INFERENCE"
    ],
    "decision_relevance": "The source mechanism of F-1 is repaired at this head. rust-core job 150541636101 ran deadline_returns_while_external_stdin_reader_retains_the_pipe and recorded ok.",
    "disposition": "ACCEPTED",
    "id": "F-1",
    "impact": "The original blocking write is no longer present. Bounded stdin is marked nonblocking, and WouldBlock retries through the cancellable poll.",
    "mechanism": "Bounded Rust stdin writes wait for POLLOUT, then perform a blocking write of up to 512 bytes. Cancellation wakes poll and does not interrupt a blocked write. After the deadline, the runner joins the writer, so a remaining reader can keep the call from returning.",
    "origin": "INTRODUCED",
    "prevalence": "The original hang required a write that blocked after POLLOUT and a reader that remained open.",
    "severity": "HIGH",
    "sources": [
      "repo:crates/git-locks-core/src/git.rs#L471-L497@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:crates/git-locks-core/src/unix/pipe.rs#L7-L16@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L180-L264@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "successor-1c3d79e/seal/ci/rust-core-150541636101.stripped.log"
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
      "successor-1c3d79e/seal/pr-body.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "REPORTED"
    ],
    "decision_relevance": "The clippy failure is not present in the sealed source. rust-core for this head completed successfully, including cargo clippy --locked --workspace --all-targets -- -D warnings.",
    "disposition": "ACCEPTED",
    "id": "F-4",
    "impact": "The intermediate head failed rust-core before tests ran. This head converts the fixture pid with i32::try_from.",
    "mechanism": "The stdin-retain regression cast a u32 process id to i32, which clippy::cast_possible_wrap rejects under the workspace pedantic deny.",
    "origin": "INTRODUCED",
    "prevalence": "The cast is in the new regression only.",
    "severity": "MODERATE",
    "sources": [
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L230@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "successor-cc8bff8 observation of rust-core job 150541093806",
      "successor-1c3d79e/seal/ci/rust-core-150541636101.stripped.log"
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
    "impact": "The test uses real elapsed time rather than a controlled clock. Existing bounded tests already call Instant::now. The clock lint scans the test directory and does not scan this Rust file.",
    "mechanism": "The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound.",
    "severity": "LOW",
    "sources": [
      "repo:crates/git-locks-core/src/git/bounded_tests.rs#L186-L263@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50",
      "repo:scripts/lint-test-clocks.py#L62-L76@1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50"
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
    "claim": "Prior finding F-1 is repaired at this head.",
    "id": "C-13"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The stdin-retain fixture PID conversion satisfies clippy::cast_possible_wrap.",
    "id": "C-14"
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
    "disposition": "ARCHIVE",
    "id": "P-1",
    "rationale": "Triage performed source inspection only and did not execute a local probe. The retained-reader regression is already a maintained test. rust-core job 150541636101 recorded that regression as ok. Mutation calibration was not performed in this case."
  }
]
```

## Coverage matrix

```json
[
  {
    "detail": "Deadline polling, cancellation, nonblocking stdin writes, and WouldBlock retry were inspected in source. rust-core job 150541636101 ran the bounded Git tests, including deadline_returns_while_external_stdin_reader_retains_the_pipe, deadline_terminates_owned_helper, deadline_drains_inherited_stdout_after_leader_exit, and deadline_returns_while_the_harness_retains_git_output, and recorded each as ok. This case observed that log. It did not execute the tests locally. Darwin runtime was not observed. Remaining-budget variation near expiry was not separately exercised.",
    "row": "Polling or retry loops",
    "status": "EXERCISED"
  },
  {
    "detail": "The change does not decide acceptance from a saved receipt.",
    "row": "Saved positive evidence",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection covered GIT_ADMISSION_BUDGET selection, the budgeted Rust source, pipe_ready cancellation, nonblocking stdin writes, and the Spawn versus Io classification of a pre-spawn pipe failure. Runtime disagreement cases were not executed locally.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "detail": "The change adds no recovery command. Lifecycle and publication error mapping was inspected in source.",
    "row": "CLI and recovery commands",
    "status": "INAPPLICABLE"
  },
  {
    "detail": "Source inspection, assembled-binary comparison, and git diff --check against origin/main were performed. rust-core for this head ran cargo fmt, cargo clippy with -D warnings, and cargo test --locked --workspace, and completed successfully. Host lint and the Docker suites were not run in this case.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
[
  "The requested examination of 9f61148729a9e44787de4711cbd2270f1c01ea6c is historical. That head returned CHANGES_REQUIRED because F-1 remained open. Before that verdict was issued, the head advanced to cc8bff800905d5bf02d45ae4859580c5d549caeb and then to 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50.",
  "This examination continues past the round budget of 2 because the sealed head advanced before issue, and current merge readiness requires reassessment of the new head.",
  "Review basis is DELTA_ANCESTOR from 9f61148729a9e44787de4711cbd2270f1c01ea6c to 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50.",
  "Tier is triage. The user requested Holmes sequential triage only.",
  "Repository preferences file .bakerstreetrc was absent at the subject worktree root. prepare_header applied ordinary defaults plus explicit --plain and --tier triage.",
  "Watson, Moriarty, recall, and probe triage were not performed.",
  "Fresh blind code pass was not performed. The delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable. That coverage limit stays visible.",
  "F-1 is withdrawn at this head as a source repair: bounded stdin is nonblocking, and WouldBlock retries through pipe_ready. rust-core job 150541636101 recorded deadline_returns_while_external_stdin_reader_retains_the_pipe as ok.",
  "F-4 is withdrawn at this head. The fixture pid uses i32::try_from. rust-core clippy completed successfully.",
  "C-7 is SUPPORTED by source correspondence and by the reported rust-core pass of the retained-reader regression and the surrounding bounded Git tests. The claim is limited to that observed Linux CI run and the inspected source. This case did not execute the regression locally.",
  "The earlier draft withheld READY because the retained-reader regression had not yet been observed. That investigation obligation is closed by the rust-core log for this head.",
  "F-2, F-3, and F-5 remain follow-ups below HIGH severity and do not prevent READY.",
  "READY is the Baker Street verdict for the examined behavior of 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50. The head is not merge-ready while repository merge-gate items remain incomplete. At observation, CI run 48945896193 was still in progress; lint-and-test had not completed; CodeRabbit CHANGES_REQUESTED remained; a hosted-fast receipt for this head was present in a parallel case store and was not required to replace this verdict.",
  "Merging remains with the reviewer or code owner after the other merge requirements are met.",
  "Suites and the Rust preview were not executed in this case.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
