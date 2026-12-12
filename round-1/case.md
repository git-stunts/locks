<!-- case-input-sha256: 78588927f81396e17c7da5c67c5df492a2593797bb7b1fdec62b87e8804d7ea3 -->

# Case locks-pr-452-60970ed3-r1

Decision: CHANGES_REQUIRED.

## Case header

```json
{
  "acceptance_criteria": [
    "A verified native Linux candidate enters the existing guarded parity runner at the same digest as the signed checksum. There is no rebuild or stripping in this path.",
    "A bad signature, changed binary, wrong source, or unsupported target is refused before running the candidate.",
    "The receipt names the source, target, exact executable digest, and signature evidence. It attributes each result to the fixture or source-level test that actually ran.",
    "A deterministic guarded negative control and a shipment-appropriate positive path verify the integration. If a native signed runner is unavailable, retain that pending verification explicitly.",
    "Existing default preview inputs and routine CI keep working. Signed-candidate parity is an explicit additional path.",
    "The merge of main keeps fd-checked evidence reads from main while retaining the shared evidence_integrity module."
  ],
  "audience": "Pull request reviewers, maintainers, and operators who run signed Linux parity.",
  "authorized_actions": "Inspect the sealed candidate, run bounded probes in scratch space, write case files outside the subject checkout, and file the review to the pull request evidence branch baker-street/pr-452. Do not mutate test/451-signed-parity. Do not merge.",
  "authorized_tools": "git, gh, python3.12, docker via scripts/docker-run.py, file inspection, Baker Street packet and case builders, file_report.py",
  "budget": "Standard-tier sequential review of the current sealed head, with bounded guarded probes. The earlier examination of 86ef96f7 is historical. Stop when the scoped decision is supported or remaining obligations are recorded.",
  "capabilities": "One sequential reviewer context. Continuation of the same agent is available. Separate worktrees exist. Docker 29.8.2 linux aarch64 is available. GitHub CLI is authenticated as flyingrobots, the pull request author. Fresh independent investigator contexts are not used; labeled sequential passes are used instead.",
  "case_id": "locks-pr-452-60970ed3-r1",
  "evidence_locations": "Current-head scratch worktree; historical papers under the earlier case directory for 86ef96f7; GitHub pull request 452 metadata.",
  "execution": "Review probes run in a separate scratch directory. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected. The machine instructions name no host git-locks store, so no host Docker lock was taken.",
  "phase": "decision",
  "plain": true,
  "prior_case": "NONE",
  "requested_decision": "Baker Street verdict on whether PR 452 at the sealed head may be treated as READY for merge consideration. Do not merge.",
  "review_basis": "FULL",
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 1,
  "scope": "Verify signed Linux parity candidates before execution. Include host verification, worker recheck, candidate selection, evidence publication, the merge of main that kept the shared evidence_integrity module, and the later loop-variable lint repair. Exclude native macOS terminal execution, building or publishing new release assets, changing CI routing, and deciding the full parity verdict.",
  "sealed_basis": {
    "base": "065f79905beda1e4567f9858295e765f991de83b",
    "dirty_untracked": [
      {
        "bytes": 7833,
        "note": "Untracked worktree log; not attributed to HEAD",
        "path": ".graft/logs/mcp-runtime.ndjson",
        "sha256": "e4d59cd3c71a204d58630c35a98c4f0cfb45a2fbae91e4185ae043a6cb138383"
      }
    ],
    "head": "60970ed3d8113d70b59e1ac2cf109724333449d1",
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "parent": "86ef96f7e071055b5aa4577df77acda0faf493fb",
    "prior_sealed_head": "86ef96f7e071055b5aa4577df77acda0faf493fb",
    "repository": "git-stunts/locks",
    "worktree": "locks-wt-452"
  },
  "separation": "Labeled sequential passes in one context. The earlier head was examined before this head advanced. Sibling outputs are not isolated by process. Front office did not author the pull request.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, sealed head 60970ed3d8113d70b59e1ac2cf109724333449d1",
  "tier": "standard",
  "write_directory": "case-store/pr-452-60970ed3"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 1
- MODERATE: 1
- LOW: 1
- INFORMATIONAL: 0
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
      "EXECUTED"
    ],
    "decision_relevance": "The acceptance criterion that the merge of main keeps fd-checked evidence reads is unmet. An open HIGH finding prevents READY.",
    "disclosure": "UNDISCLOSED to maintainers who rely on the merge message claim that the shared module already contains descriptor-checked reads. DISCLOSED to anyone who runs test/evidence-verifier.py.",
    "disposition": "REQUIRED_REPAIR",
    "id": "F-1",
    "impact": "Merging this head replaces main's descriptor-checked retained-evidence reader with pathname reads. A symlink manifest and a directory-alias file target verify. A later consumer or signed publication check can accept evidence that main refuses.",
    "intentionality": "NO",
    "mapping": [
      "H-F-1",
      "M-F-1",
      "W-F-1"
    ],
    "mechanism": "The merge kept scripts/evidence_integrity.py as the retained-evidence reader. That module reads manifests with manifest_path.read_bytes() and listed files with path.read_bytes() after lstat. Main opens each path component with O_NOFOLLOW and reads the inspected descriptor.",
    "next_check": "After R-1, guarded test/evidence-verifier.py must exit 0, and a symlink manifest and directory alias must fail closed.",
    "origin": "INTRODUCED",
    "prevalence": "Observed on every guarded run of the maintained descriptor test and on the symlink and directory-alias probe at this head.",
    "related_claims": [
      "H-C-5",
      "H-C-7",
      "W-F-1"
    ],
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH because the change loses the retained-evidence identity check that main ships and that docs/testing.md still requires. It is not CRITICAL: ordinary committed hashes still verify, and the defect does not by itself destroy required data.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L60-L101@60970ed3d8113d70b59e1ac2cf109724333449d1",
      "repo:test/observation/verify-evidence.py#L24-L26@60970ed3d8113d70b59e1ac2cf109724333449d1",
      "repo:docs/testing.md#L328-L332@60970ed3d8113d70b59e1ac2cf109724333449d1",
      "repo:test/evidence-verifier.py#L96-L139@60970ed3d8113d70b59e1ac2cf109724333449d1",
      "evidence/moriarty/evidence-verifier.stdout.txt",
      "evidence/moriarty/symlink-probe.stdout.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation on the current head.",
    "disclosure": "DISCLOSED by the earlier CI lint-container failure and by the later repair commit message.",
    "disposition": "ACCEPTED",
    "id": "F-2",
    "impact": "The historical lint failure blocked the required lint gate. On the current head, guarded make lint-container exits 0.",
    "intentionality": "NO",
    "mapping": [
      "H-F-2",
      "M-F-2"
    ],
    "mechanism": "At historical head 86ef96f7e071055b5aa4577df77acda0faf493fb, nested prepare() in test/release-verify.py closed over loop variables worker and report, and Ruff B023 failed the lint gate. The current head binds those names as default arguments.",
    "next_check": "None on this head.",
    "origin": "INTRODUCED",
    "prevalence": "Present at 86ef96f7; not reproduced at 60970ed3.",
    "related_claims": [
      "H-C-6"
    ],
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE at the historical head because the lint gate failed before later suites. The defect is absent from the current head.",
    "sources": [
      "repo:test/release-verify.py#L512-L513@60970ed3d8113d70b59e1ac2cf109724333449d1",
      "evidence/moriarty/lint-container.stdout.txt",
      "evidence/moriarty/lint-container.exit.txt"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "A LOW follow-up does not prevent a decision. It is listed under batched follow-ups.",
    "disclosure": "DISCLOSED in the body as results for named earlier commits.",
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "impact": "A maintainer reading the body sees earlier-head receipts. The body also states that required CI gates the merge, which limits treating those receipts as current-head proof.",
    "intentionality": "UNKNOWN",
    "mapping": [
      "W-C-2"
    ],
    "mechanism": "The pull request body cites verification receipts for earlier heads and does not report verification of 60970ed3d8113d70b59e1ac2cf109724333449d1.",
    "next_check": "Update the body when the next head is prepared.",
    "origin": "INTRODUCED",
    "prevalence": "Present in the current pull request body.",
    "related_claims": [
      "W-C-2"
    ],
    "repair": "R-3",
    "severity": "LOW",
    "severity_rationale": "LOW because the stale citations are incomplete current-head evidence, while the stated merge gate remains CI.",
    "sources": [
      "pull request 452 body, SHA-256 b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770"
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
    "limits": "Native x86-64 execution was not observed on this host.",
    "proposition": "A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-2",
    "limits": "The harness uses a Cosign shim. Real Cosign was not re-executed in this case.",
    "proposition": "A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-3",
    "limits": "A native successful fixture run was not executed on this ARM64 Docker host.",
    "proposition": "The receipt names source, target, executable digest, and signature evidence, and attributes each result to the fixture or source-level test that actually ran."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE"
    ],
    "id": "C-4",
    "limits": "Complete CI on this head was pending during the case.",
    "proposition": "Existing default preview inputs remain the ordinary path; signed-candidate parity is an explicit additional path."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-5",
    "limits": "Ordinary retained-target hashes still verify.",
    "proposition": "The merge of main keeps descriptor-checked evidence reads from main while retaining the shared evidence_integrity module."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-6",
    "limits": "Hosted CI lint was pending.",
    "proposition": "Guarded Python lint is silent on the current head."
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
  "F-3"
]
```

## Probe triage

```json
[
  {
    "contract": "Descriptor-checked retained-evidence reads",
    "disposition": "PROMOTE",
    "id": "P-1",
    "origin": "M-A-1",
    "rationale": "test/evidence-verifier.py already expresses the contract and fails on this head. Keep it as the acceptance check for R-1.",
    "validation": "PROPOSED as the post-repair check; the suite itself is already maintained."
  },
  {
    "contract": "Symlink manifests and directory aliases fail closed",
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-2",
    "origin": "M-A-2",
    "rationale": "The maintained suite already covers a symlink manifest and a directory alias through the CLI. The investigative probe stays archived.",
    "validation": "PROPOSED pending R-1."
  },
  {
    "contract": "Guarded lint is silent",
    "disposition": "ARCHIVE",
    "id": "P-3",
    "origin": "M-A-3",
    "rationale": "The lint run is investigative evidence. The repository already maintains make lint-container.",
    "validation": "EXECUTED on the current head."
  },
  {
    "contract": "Signed candidate admission",
    "disposition": "ARCHIVE",
    "id": "P-4",
    "origin": "M-A-4",
    "rationale": "The harness passed. No new maintained test is proposed from this negative result.",
    "validation": "EXECUTED."
  },
  {
    "contract": "Parity reporting classification",
    "disposition": "ARCHIVE",
    "id": "P-5",
    "origin": "M-A-5",
    "rationale": "The suite passed.",
    "validation": "EXECUTED."
  },
  {
    "contract": "Ordinary retained-target hash verification",
    "disposition": "ARCHIVE",
    "id": "P-6",
    "origin": "M-A-6",
    "rationale": "Matching digests do not test the descriptor contract.",
    "validation": "EXECUTED."
  }
]
```

## Coverage matrix

```json
[
  {
    "attempts": [],
    "outcome": "N/A",
    "reason": "Signed admission does not poll.",
    "row": "Polling or retry loops",
    "status": "INAPPLICABLE"
  },
  {
    "attempts": [
      "M-A-4"
    ],
    "outcome": "NOT_REPRODUCED for a harness failure",
    "property": "A later mutation of retained verification files is refused after a valid record.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on x86-64."
  },
  {
    "attempts": [
      "M-A-4",
      "M-A-1"
    ],
    "outcome": "CONFIRMED_FINDING for evidence identity reads",
    "property": "Candidate identity is checked before startup; evidence identity reads follow the retained-evidence contract.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between lstat and read_bytes."
  },
  {
    "attempts": [
      "M-A-4"
    ],
    "outcome": "NOT_REPRODUCED",
    "property": "Launcher argument and destination checks.",
    "row": "CLI and recovery commands",
    "status": "EXERCISED",
    "untested": "No generated recovery command is part of this change."
  },
  {
    "attempts": [
      "M-A-3",
      "M-A-1"
    ],
    "outcome": "Lint passed; evidence-verifier failed.",
    "property": "Guarded lint and the maintained evidence-verifier suite.",
    "row": "Repository conventions",
    "status": "EXERCISED",
    "untested": "Complete hosted CI."
  }
]
```

## Notes

```json
"Decision CHANGES_REQUIRED for open HIGH finding F-1. Path to READY is repair R-1 of F-1. F-2 is withdrawn after verified repair on this head. F-3 is a LOW follow-up. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The fresh blind code pass of the lint repair was not performed because no fresh context was available. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
