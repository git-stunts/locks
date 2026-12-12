<!-- case-input-sha256: 00a4b67dc98a68263d5ce4a39a6661802df051fd8349520ad428a474b60b7766 -->

# Provisional findings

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
