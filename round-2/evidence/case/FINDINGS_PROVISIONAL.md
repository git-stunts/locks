<!-- case-input-sha256: 1d40661641a9195d8a301732ab4906ae9fa191704815c71f1367d7ebd0755df4 -->

# Provisional findings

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
