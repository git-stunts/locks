<!-- case-input-sha256: 699c8d4f9c40375cafb911e5f4a804f596631a501d55d7ac55c90eae4661f260 -->

# Provisional findings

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
