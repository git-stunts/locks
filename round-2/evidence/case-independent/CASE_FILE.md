<!-- case-input-sha256: fe4f506ed0a871c99797d6cda40374a51ed04471116bee0b01faf4194e59879d -->

# Case locks-pr-452-dde46345-independent-r2

Decision: READY.

## Case header

```json
{
  "acceptance_criteria": [
    "A verified native Linux candidate enters the existing guarded parity runner at the same digest as the signed checksum. There is no rebuild or stripping in this path.",
    "A bad signature, changed binary, wrong source, or unsupported target is refused before running the candidate.",
    "The receipt names the source, target, exact executable digest, and signature evidence. It attributes each result to the fixture or source-level test that actually ran.",
    "A deterministic guarded negative control and a shipment-appropriate positive path verify the integration. If a native signed runner is unavailable, retain that pending verification explicitly.",
    "Existing default preview inputs and routine CI keep working. Signed-candidate parity is an explicit additional path.",
    "Document invocation with an existing signed bundle and how to read the result.",
    "Keep source-level Rust renewal evidence distinct from the exercised binary's CLI evidence.",
    "The merge of main keeps fd-checked evidence reads from main while retaining the shared evidence_integrity module."
  ],
  "audience": "Pull request reviewers, maintainers, and operators who run signed Linux parity.",
  "author_overlap": "none: reviewer did not author this pull request",
  "authorized_actions": "Inspect the sealed candidate, run bounded probes in scratch space and the guarded Docker worker, write case files outside the subject checkout, and file the review to baker-street/pr-452. Do not mutate test/451-signed-parity. Do not merge.",
  "authorized_tools": "git, gh, python3.12, docker via scripts/docker-run.py or make targets, file inspection, Baker Street packet and case builders, file_report.py",
  "budget": "Standard-tier sequential review with bounded guarded probes. Stop when the scoped decision is supported or remaining obligations are recorded.",
  "capabilities": {
    "bounded_execution": "available: Docker on Darwin arm64",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: this reviewer must not spawn additional subagents",
    "remote_operations": "gh authenticated as flyingrobots",
    "separate_worktrees": "available"
  },
  "case_id": "locks-pr-452-dde46345-independent-r2",
  "evidence_locations": [
    "sealed copies of reviewed files",
    "guarded probe outputs under evidence/",
    "https://github.com/git-stunts/locks/pull/452",
    "https://github.com/git-stunts/locks/issues/451"
  ],
  "execution": "Review probes run in a separate scratch directory under the case store. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout or copy .git into the worker. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected.",
  "phase": "decision",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-452-60970ed3-independent-r1",
    "reviewed_head": "60970ed3d8113d70b59e1ac2cf109724333449d1"
  },
  "requested_decision": "Baker Street verdict on whether PR 452 satisfies the recorded acceptance criteria for signed Linux parity verification. This is the Baker Street verdict only. Do not merge.",
  "review_basis": "FULL",
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 2,
  "scope": "FULL examination of signed Linux parity verification, reassessed at the current head after the requested head advanced. Include host verification, worker recheck, candidate selection, receipt attribution, evidence publication, descriptor-checked retained-evidence reads, documentation, changelog, and tests. DELTA_ANCESTOR from 86ef96f was not used because no prior full case was filed for that head.",
  "sealed_basis": {
    "base": "065f79905beda1e4567f9858295e765f991de83b",
    "branch": "test/451-signed-parity",
    "dirty_inputs": "untracked .graft/logs/mcp-runtime.ndjson sha256 b2255ff1268d5feff59298f937fdea74b1e43992a2f2c12c4ca869787005f936 bytes 9283, not attributed to HEAD",
    "head": "dde46345b01596020f065241e6e3113d93272ba5",
    "historical_heads": [
      "60970ed3d8113d70b59e1ac2cf109724333449d1",
      "60f342eb279b1b07be08be139e7dbf3f0f88b82b"
    ],
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "pr_body_sha256": "b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770",
    "pr_title": "Verify signed Linux parity candidates before execution",
    "repository": "github.com/git-stunts/locks",
    "requested_head": "60970ed3d8113d70b59e1ac2cf109724333449d1",
    "tree_note": "Current-head sealed files are recorded in seal/manifest.json",
    "working_tree_head_at_seal": "dde46345b01596020f065241e6e3113d93272ba5"
  },
  "separation": "Labeled sequential passes in one context. Fresh investigator contexts are unavailable. Sibling outputs are not isolated by process. Front office did not author the pull request. Prior exposure includes pull-request comments that describe earlier review findings.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, sealed head dde46345b01596020f065241e6e3113d93272ba5 against origin/main 065f79905beda1e4567f9858295e765f991de83b",
  "tier": "standard",
  "timestamp": "2026-12-12T06:46:00Z",
  "write_directory": "case store outside the subject checkout"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 1
- MODERATE: 1
- LOW: 2
- INFORMATIONAL: 0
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
      "EXECUTED"
    ],
    "decision_relevance": "This finding required CHANGES_REQUIRED at 60970ed. It is withdrawn at dde46345 after verified repair and does not remain an open obligation.",
    "disclosure": "UNDISCLOSED to maintainers at 60970ed; the merge comment said the shared module already contained descriptor-checked reads. Later disclosed by the repair commit.",
    "disposition": "ACCEPTED",
    "historical_status_at_60970ed": "CONFIRMED REQUIRED_REPAIR",
    "id": "F-1",
    "impact": "At 60970ed, retained-evidence verification accepted a parent symlink and a symlink manifest, and test/evidence-verifier.py failed. A maintainer relying on the descriptor contract would treat aliased evidence as verified.",
    "intentionality": "NO",
    "mechanism": "At 60970ed, the merge of main kept the shared evidence_integrity module but read manifests with read_bytes() and listed files with path.read_bytes() after lstat. Descriptor-checked reads from main issue 267 were absent.",
    "next_check": "Keep evidence-verifier.py passing and keep parent-symlink and symlink-manifest refusals.",
    "origin": "INTRODUCED",
    "prevalence": "Reproduced at 60970ed. Not reproduced at 60f342e or dde46345.",
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH while open because the missing descriptor checks are a serious integrity failure of retained-evidence verification. Withdrawn at the current head after the restored reader and passing checks.",
    "sources": [
      "repo:scripts/evidence_integrity.py@5866fa790d686cfd9786e0481ea70581c10626c3",
      "repo:scripts/evidence_integrity.py#L65-L92@1bf74711cc5adbd1400d7740678d66be7bd75cff",
      "evidence/moriarty/evidence-verifier.stdout.txt",
      "evidence/moriarty/probe-evidence-alias.stdout",
      "evidence/moriarty/probe-evidence-manifest-alias.stdout"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED",
      "REPORTED"
    ],
    "decision_relevance": "This finding required CHANGES_REQUIRED at 60f342e. It is withdrawn at dde46345 after verified repair and does not remain an open obligation.",
    "disclosure": "DISCLOSED by the later fixture comment, which names the symlink refusal.",
    "disposition": "ACCEPTED",
    "historical_status_at_60f342e": "CONFIRMED REQUIRED_REPAIR",
    "id": "F-2",
    "impact": "At 60f342e, the maintained signed receipt test failed, and CI shard 4 failed with the same assertion. Production receipt verification resolves the output directory first, and the evidence CLI resolves --root.",
    "intentionality": "NO",
    "mechanism": "At 60f342e, restored read_regular walks path components with O_NOFOLLOW. The ARM refusal fixture created its output under /work/artifacts, a symlink to /evidence/artifacts, then called verify on that unresolved path. Verification failed with not a directory in path: receipt.json.",
    "next_check": "Keep guarded release-verify.py passing and keep evidence-verifier.py passing.",
    "origin": "INTRODUCED",
    "prevalence": "Reproduced at 60f342e. Not reproduced at dde46345.",
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE while open because the maintained complete-tier suite and CI shard failed, while production verification used the resolved path. Withdrawn at the current head after the fixture moved to /evidence/artifacts.",
    "sources": [
      "repo:test/release-verify.py#L553-L556@2076cc9034aa08fc8bc1a18aba585ee8110c63a0",
      "repo:scripts/linux-parity.py#L357-L377@e1d1ec35b21142da0e8b7897a9b9ead52519f919",
      "evidence/moriarty/release-verify.stdout.txt",
      "evidence/moriarty/probe-artifacts-symlink.stdout",
      "evidence/moriarty/cli-root-probe.stdout.txt"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "A LOW follow-up does not prevent READY.",
    "disclosure": "DISCLOSED in the body as results for named earlier commits.",
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "impact": "A maintainer who treats the cited receipts as current-head evidence would rely on earlier commits. The body also states that required CI gates the merge.",
    "intentionality": "UNKNOWN",
    "mechanism": "The pull request body cites verification receipts for earlier heads, including d6d5288, faf0b51, and d2e043b, and does not report verification of dde46345b01596020f065241e6e3113d93272ba5.",
    "next_check": "Update the body to cite verification of the current head.",
    "origin": "INTRODUCED",
    "prevalence": "Present in the current pull request body.",
    "repair": "R-3",
    "severity": "LOW",
    "severity_rationale": "LOW because the stale citations are incomplete current-head evidence, while the stated merge gate remains complete CI.",
    "sources": [
      "pull request 452 body, SHA-256 b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation.",
    "disclosure": "DISCLOSED by the repair commit message.",
    "disposition": "ACCEPTED",
    "id": "F-4",
    "impact": "The earlier lint failure blocked lint-container. The binding is present at the requested head and later heads.",
    "intentionality": "NO",
    "mechanism": "Nested prepare() in the signed-parity verifier fixture previously closed over loop variables worker and report, which Ruff reports as B023. At 60970ed those names are bound as defaults.",
    "next_check": "Keep lint-container passing.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced at 60970ed or dde46345.",
    "repair": "R-4",
    "severity": "LOW",
    "severity_rationale": "LOW while open as a lint defect. Withdrawn because the repair is present and guarded lint-container passed at the current head.",
    "sources": [
      "repo:test/release-verify.py@2076cc9034aa08fc8bc1a18aba585ee8110c63a0",
      "evidence/moriarty/lint-container.exit.txt"
    ],
    "status": "WITHDRAWN"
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
    "limits": "Native Linux x86-64 fixture execution was not run. The pull request body retains that pending verification.",
    "proposition": "A verified signed Linux candidate is selected at the signed checksum digest, without rebuild or stripping in this path."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-2",
    "limits": "The suite uses fixture doubles for parts of the host handoff. Real Cosign against the historical signed bundle is reported in the pull request body and was not re-executed in this case.",
    "proposition": "A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-3",
    "limits": "Native successful fixture execution was not observed on this ARM64 worker.",
    "proposition": "The receipt names source, target, executable digest, and signature evidence, and attributes results to the fixture or source-level test that actually ran."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-4",
    "limits": "This claim is refuted at historical head 60970ed.",
    "proposition": "The current head keeps descriptor-checked evidence reads."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-5",
    "limits": "This claim is refuted at historical head 60f342e. Direct verification of an unresolved /work/artifacts path still fails, which is the descriptor contract. Production verification resolves the directory first, and the evidence CLI resolves --root.",
    "proposition": "The maintained signed receipt test can verify a receipt written by the ARM refusal path."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-6",
    "limits": "Guarded lint-container exited 0 at dde46345.",
    "proposition": "The nested prepare() closure binds worker and report."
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
  "F-3"
]
```

## Probe triage

```json
[
  {
    "disposition": "ARCHIVE",
    "id": "P-1",
    "intended_contract": "Path components are opened without following links, and a symlink manifest is not a regular file.",
    "linked_repairs": [
      "R-1"
    ],
    "originating_attempt": "M-A-2 and M-A-9",
    "rationale": "The maintained evidence-verifier suite already expresses the descriptor contract. The probes remain investigative evidence.",
    "validation": "EXECUTED at the current head; parent symlink, listed FIFO, listed symlink, and symlink manifest were refused."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-2",
    "intended_contract": "A valid receipt verifies on the path used by the maintained ARM test, while descriptor checks remain in force.",
    "linked_repairs": [
      "R-2"
    ],
    "originating_attempt": "M-A-6 and M-A-8",
    "rationale": "The probe distinguishes unresolved /work/artifacts verification from the resolved path. The maintained ARM test now uses the real artifacts directory. Graduation is not required for this decision.",
    "validation": "EXECUTED. Unresolved verification returned not a directory in path: receipt.json. Resolved verification returned an empty failure list. CLI verification of the unresolved root succeeded because the CLI resolves --root."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "intended_contract": "Setup failures are not product results.",
    "linked_repairs": [],
    "originating_attempt": "M-A-11",
    "rationale": "The busy-worker result and the probe-file lint failure were setup artifacts.",
    "validation": "The later clean runs are the product results."
  }
]
```

## Coverage matrix

```json
[
  {
    "attempts": [],
    "outcome": "N/A",
    "reason": "Signed admission does not poll or retry as part of the identity decision.",
    "row": "Polling or retry loops",
    "status": "INAPPLICABLE"
  },
  {
    "attempts": [
      "M-A-8",
      "M-A-9"
    ],
    "outcome": "Guarded release-verify.py passed 25 tests. Six retained targets verified.",
    "property": "A valid signed receipt can be verified after the ARM refusal path writes it, and retained targets still verify.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on Linux x86-64."
  },
  {
    "attempts": [
      "M-A-8",
      "M-A-9"
    ],
    "outcome": "Source inspection and the maintained suites support the identity checks. Alias probes refused the symlink cases.",
    "property": "Host record digest, inventory, source, target, and executable digest are checked before startup. Descriptor identity checks reject symlink manifests and directory aliases.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between inspection and read."
  },
  {
    "attempts": [
      "M-A-8"
    ],
    "outcome": "Source and the maintained suite cover the wiring. Native signed execution was not exercised.",
    "property": "The documented launcher and worker flags select the signed executable.",
    "row": "CLI and recovery commands",
    "status": "NOT_EXERCISED",
    "untested": "Native Linux x86-64 CLI parity, retained as pending in the pull request body."
  },
  {
    "attempts": [
      "M-A-10"
    ],
    "outcome": "lint-container exited 0. check-fast passed for dde46345. release-verify.py, evidence-verifier.py, and parity-results.py passed.",
    "property": "Guarded lint, fast tier, and the maintained signed-parity suites.",
    "row": "Repository conventions",
    "status": "EXERCISED",
    "untested": "Complete hosted CI was still running when last inspected and remains the merge gate."
  }
]
```

## Notes

```json
"Decision READY at dde46345b01596020f065241e6e3113d93272ba5. The requested head 60970ed3d8113d70b59e1ac2cf109724333449d1 is historical CHANGES_REQUIRED because F-1 was open there. The intermediate head 60f342eb279b1b07be08be139e7dbf3f0f88b82b is historical CHANGES_REQUIRED because F-2 was open there. F-1 and F-2 are withdrawn after verified repair. F-4 is withdrawn after the B023 binding. F-3 is a LOW follow-up: update the pull request body to cite verification of the current head. R-1 and R-2 are VALIDATED. R-3 remains PROPOSED. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The fresh blind code pass was not performed because no fresh context was available. Complete hosted CI was not awaited and remains the merge gate. A fast-tier pass is feedback and does not substitute for complete CI. Direct verification of an unresolved /work/artifacts path still refuses a valid receipt; production receipt verification resolves the directory first, and the evidence CLI resolves --root. Untracked worktree log was not attributed to HEAD. Checker basis: SEQUENTIAL_SELF_CHECK. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
