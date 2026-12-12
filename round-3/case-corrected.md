<!-- case-input-sha256: 52e94db077979ec6d3f46ebadecd5128ad5becc13a034bdfa5013ac57efa52e9 -->

# Case locks-pr-452-dde46345-r3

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
    "The merge of main keeps fd-checked evidence reads from main while retaining the shared evidence_integrity module."
  ],
  "audience": "Pull request reviewers, maintainers, and operators who run signed Linux parity.",
  "authorized_actions": "Inspect the sealed candidate, run bounded probes in scratch space, write case files outside the subject checkout, and file the review to the pull request evidence branch baker-street/pr-452. Do not mutate test/451-signed-parity. Do not merge.",
  "authorized_tools": "git, gh, python3.12, docker via scripts/docker-run.py, file inspection, Baker Street packet and case builders, file_report.py",
  "budget": "Standard-tier sequential reassessment of the current sealed head, with bounded guarded probes. Stop when the scoped decision is supported or remaining obligations are recorded.",
  "capabilities": "One sequential reviewer context. Continuation of the same agent is available. Separate worktrees exist. Docker 29.8.2 linux aarch64 is available. GitHub CLI is authenticated as flyingrobots, the pull request author. Fresh independent investigator contexts are not used; labeled sequential passes are used instead.",
  "case_id": "locks-pr-452-dde46345-r3",
  "evidence_locations": "Current-head scratch worktree; prior case papers for 60f342eb, 60970ed3, and 86ef96f7; GitHub pull request 452 metadata.",
  "execution": "Review probes run in a separate scratch directory. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected. The machine instructions name no host git-locks store, so no host Docker lock was taken.",
  "phase": "decision",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-452-60f342eb-r2",
    "reviewed_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b"
  },
  "requested_decision": "Baker Street verdict on whether PR 452 at the sealed head may be treated as READY for merge consideration. Do not merge.",
  "review_basis": {
    "from_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "method": "DELTA_ANCESTOR",
    "to_head": "dde46345b01596020f065241e6e3113d93272ba5"
  },
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 3,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR reassessment from 60f342eb279b1b07be08be139e7dbf3f0f88b82b to dde46345b01596020f065241e6e3113d93272ba5. Examine the changed hunks in test/release-verify.py, the contracts, callers, and tests they touch, and every prior finding, including repaired findings checked anew. Include signed Linux parity admission as surrounding contract. Exclude native macOS terminal execution, building or publishing new release assets, changing CI routing, and deciding the full parity verdict.",
  "sealed_basis": {
    "base": "065f79905beda1e4567f9858295e765f991de83b",
    "dirty_untracked": [
      {
        "bytes": 11894,
        "note": "Untracked worktree log; not attributed to HEAD",
        "path": ".graft/logs/mcp-runtime.ndjson",
        "sha256": "507bf4c3ac31e409da5dd995f0948a3620cd1d1e3527716a91b435261ba66506"
      }
    ],
    "head": "dde46345b01596020f065241e6e3113d93272ba5",
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "parent": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "repository": "git-stunts/locks",
    "tree": "47a13fc794f5383bac9d8b6918aeb54d9bc4705c",
    "worktree": "locks-wt-452"
  },
  "separation": "Labeled sequential passes in one context. This reassessment follows earlier examinations of ancestor heads. Sibling outputs are not isolated by process. Front office did not author the pull request.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, sealed head dde46345b01596020f065241e6e3113d93272ba5",
  "tier": "standard",
  "write_directory": "case-store/pr-452-dde46345-bs"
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
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation.",
    "disclosure": "DISCLOSED by the earlier repair commit message.",
    "disposition": "ACCEPTED",
    "id": "F-1",
    "impact": "The earlier missing descriptor checks remain present on this head for retained-evidence fixtures whose roots have no symlink ancestors.",
    "intentionality": "NO",
    "mechanism": "The merge had kept pathname reads in scripts/evidence_integrity.py. The current head still ports read_regular into that module and uses it for manifests and listed files.",
    "next_check": "Keep evidence-verifier passing after later repairs.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head for the maintained suite.",
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH when open. Withdrawn after verified repair of the retained-evidence descriptor contract.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/moriarty/evidence-verifier.stdout.txt",
      "evidence/moriarty/symlink-probe.stdout.txt"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "EXECUTED",
      "REPORTED"
    ],
    "decision_relevance": "Withdrawn after verified repair.",
    "disclosure": "DISCLOSED by the earlier lint failure and later repair.",
    "disposition": "ACCEPTED",
    "id": "F-2",
    "impact": "Guarded lint and CI lint passed.",
    "intentionality": "NO",
    "mechanism": "The earlier B023 lint failure remains repaired on this head.",
    "next_check": "None on this head.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head.",
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open. Withdrawn after verified repair.",
    "sources": [
      "evidence/moriarty/lint-container.exit.txt",
      "CI suite (lint-container) passed on this head"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "A LOW follow-up does not prevent a decision.",
    "disclosure": "DISCLOSED in the body as results for named earlier commits.",
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "impact": "A maintainer reading the body sees earlier-head receipts. The body also states that required CI gates the merge.",
    "intentionality": "UNKNOWN",
    "mechanism": "The pull request body cites verification receipts for earlier heads and does not report verification of dde46345b01596020f065241e6e3113d93272ba5.",
    "next_check": "Update the body when the next head is prepared.",
    "origin": "INTRODUCED",
    "prevalence": "Present in the current pull request body.",
    "repair": "R-3",
    "severity": "LOW",
    "severity_rationale": "LOW because the stale citations are incomplete current-head evidence, while the stated merge gate remains CI.",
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
    "decision_relevance": "The remaining direct-call refusal does not violate the CLI contract and does not block the signed path's intended verification. It is a follow-up and does not prevent READY.",
    "disclosure": "DISCLOSED by the current commit message, which states that the verifier refuses directory symlinks in the path.",
    "disposition": "FOLLOW_UP",
    "id": "F-4",
    "impact": "A caller that verifies the documented signed evidence path directly cannot accept a valid receipt. CLI verification of that path succeeds. Production receipt verification resolves the directory first. The guarded signed-parity suite passes on this head.",
    "intentionality": "NO",
    "mechanism": "read_regular walks every absolute path component without following symlinks. /work/artifacts is a symlink to /evidence/artifacts. Direct verify of a receipt under that path refuses a valid receipt. The CLI resolves the root first and succeeds. The signed ARM fixture now writes under /evidence/artifacts, so the maintained suite no longer calls direct verification through the symlink.",
    "next_check": "If the library later resolves the supplied root, recheck direct verification under /work/artifacts and confirm symlink manifests and directory aliases still fail closed.",
    "origin": "INTRODUCED",
    "prevalence": "Observed on the artifacts-symlink probe. Not observed as a suite failure on this head.",
    "repair": "R-4",
    "severity": "LOW",
    "severity_rationale": "LOW because the remaining refusal affects direct callers of an unresolved symlink path, while the CLI, resolved verification, and the maintained suite accept valid evidence. It is no longer MODERATE: the suite failure that previously blocked the signed-path checks is gone.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@dde46345b01596020f065241e6e3113d93272ba5",
      "repo:scripts/docker-run.py#L477@dde46345b01596020f065241e6e3113d93272ba5",
      "repo:scripts/linux-parity.py#L357-L377@dde46345b01596020f065241e6e3113d93272ba5",
      "repo:test/release-verify.py#L553-L636@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/moriarty/release-verify.stdout.txt",
      "evidence/moriarty/artifacts-symlink-probe.stdout.txt"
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
    "limits": "Concurrent replacement was not raced.",
    "proposition": "The shared module still opens path components without following symlinks and reads the inspected descriptor."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-2",
    "limits": "CLI verification of the same location succeeded in the probe.",
    "proposition": "Direct verification of a valid receipt under /work/artifacts succeeds."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED",
      "REPORTED"
    ],
    "id": "C-3",
    "limits": "The clean-tree lint run is the product result. Earlier setup failures are excluded.",
    "proposition": "Guarded Python lint remains silent on this head."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-4",
    "limits": "Native Linux x86-64 execution was not observed.",
    "proposition": "The signed-input harness passes on this head."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-5",
    "limits": "A live Cosign run against a downloaded release bundle was not repeated on this head.",
    "proposition": "The host launcher still pins the README Cosign workflow identity and issuer."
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
  "F-3",
  "F-4"
]
```

## Probe triage

```json
[
  {
    "disposition": "PROMOTE",
    "id": "P-1",
    "origin": "M-A-1",
    "rationale": "Keep test/evidence-verifier.py as the maintained acceptance check for descriptor reads.",
    "validation": "EXECUTED; the suite passed on this head."
  },
  {
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-2",
    "origin": "M-A-2",
    "rationale": "The maintained suite already covers symlink manifests and directory aliases.",
    "validation": "EXECUTED; those cases fail closed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "origin": "M-A-3",
    "rationale": "Lint evidence for this head, including setup failures.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "PROMOTE",
    "id": "P-4",
    "origin": "M-A-4",
    "rationale": "test/release-verify.py already expresses the signed-identity publication check and passed on this head.",
    "validation": "EXECUTED; the suite passed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-5",
    "origin": "M-A-5",
    "rationale": "The suite passed.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-6",
    "origin": "M-A-6",
    "rationale": "Ordinary retained-target hashes verified.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-7",
    "origin": "M-A-7",
    "rationale": "Investigative evidence that direct verification under /work/artifacts still refuses a valid receipt, while CLI and resolved verification succeed.",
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
      "M-A-4",
      "M-A-7"
    ],
    "outcome": "Suite passed; direct verification under /work/artifacts still refuses; CLI and resolved verification succeed.",
    "property": "A valid signed receipt can be verified after publication checks.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on x86-64."
  },
  {
    "attempts": [
      "M-A-1",
      "M-A-2",
      "M-A-4"
    ],
    "outcome": "Descriptor checks hold; the maintained suite passed.",
    "property": "Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between inspection and read."
  },
  {
    "attempts": [
      "M-A-6",
      "M-A-7"
    ],
    "outcome": "CLI verification of the /work/artifacts fixture succeeded.",
    "property": "CLI verification resolves the root.",
    "row": "CLI and recovery commands",
    "status": "EXERCISED",
    "untested": "No generated recovery command is part of this change."
  },
  {
    "attempts": [
      "M-A-1",
      "M-A-3",
      "M-A-4"
    ],
    "outcome": "Lint, evidence-verifier, and release-verify passed.",
    "property": "Guarded lint, evidence-verifier, and release-verify.",
    "row": "Repository conventions",
    "status": "EXERCISED",
    "untested": "Complete hosted CI."
  }
]
```

## Notes

```json
"Decision READY at dde46345b01596020f065241e6e3113d93272ba5. F-1 and F-2 are withdrawn after verified repair. F-3 is a LOW follow-up. F-4 remains a LOW follow-up: direct verification of an unresolved /work/artifacts path still refuses a valid receipt, while CLI verification, resolved verification, production receipt verification, and the guarded suite succeed. This round exceeds the default round budget of 2 because the head advanced for reassessment and no CRITICAL or HIGH finding remains open. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The fresh blind code pass of the repairs was not performed because no fresh context was available. Complete hosted CI was still running when inspected; required CI remains the merge gate. Untracked worktree log was not attributed to HEAD. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
