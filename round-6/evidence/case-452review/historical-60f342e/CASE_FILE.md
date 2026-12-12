<!-- case-input-sha256: 7f60c3edc316613ef8a7543f9902f4185d2d6cb09141828588a8f49968dd6aad -->

# Case locks-pr-452-60f342eb-r2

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
  "budget": "Standard-tier sequential delta review of the sealed head, with bounded guarded probes of the restored reader and surrounding contracts. Stop when the scoped decision is supported or remaining obligations are recorded.",
  "capabilities": "One sequential reviewer context. Continuation of the same agent is available. Separate worktrees exist. Docker 29.8.2 linux arm64 is available. GitHub CLI is authenticated as flyingrobots, the pull request author. Fresh independent investigator contexts are not used; labeled sequential passes are used instead. This reviewer did not author the pull request.",
  "case_id": "locks-pr-452-60f342eb-r2",
  "evidence_locations": "Sealed copies under the case evidence directory; detached probe worktree of the sealed head; prior case papers for 60970ed3; GitHub pull request 452 metadata.",
  "execution": "Review probes run in a separate scratch directory. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected. The machine instructions name no host git-locks store, so no host Docker lock was taken.",
  "phase": "decision",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-452-60970ed3-r1",
    "reviewed_head": "60970ed3d8113d70b59e1ac2cf109724333449d1"
  },
  "requested_decision": "Baker Street verdict on whether PR 452 at the sealed head may be treated as READY for merge consideration. Do not merge.",
  "review_basis": {
    "from_head": "60970ed3d8113d70b59e1ac2cf109724333449d1",
    "method": "DELTA_ANCESTOR",
    "to_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b"
  },
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 2,
  "scope": "DELTA_ANCESTOR reassessment of the restore of fd-checked evidence reads, plus prior findings F-1, F-2, and F-3. Include the shared evidence_integrity reader, its callers, and the maintained evidence-verifier tests. Signed Linux parity admission remains in scope where the delta or prior findings touch it. Exclude native macOS terminal execution, building or publishing new release assets, changing CI routing, and deciding the full parity verdict.",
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
    "head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "parent": "60970ed3d8113d70b59e1ac2cf109724333449d1",
    "prior_sealed_head": "60970ed3d8113d70b59e1ac2cf109724333449d1",
    "repository": "git-stunts/locks",
    "worktree": "locks-wt-452"
  },
  "separation": "Labeled sequential passes in one context. Watson first deposition is written before Holmes and Moriarty testimony. Sibling outputs are not isolated by process. Front office did not author the pull request.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, sealed head 60f342eb279b1b07be08be139e7dbf3f0f88b82b",
  "tier": "standard",
  "write_directory": "historical-case"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 1
- MODERATE: 2
- LOW: 1
- INFORMATIONAL: 0
- UNKNOWN: 0

## Why READY is withheld

```json
[
  "F-4"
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
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation.",
    "disclosure": "DISCLOSED by the repair commit message and the restore comment.",
    "disposition": "ACCEPTED",
    "id": "F-1",
    "impact": "The earlier missing descriptor checks are present on this head. A symlink manifest and a directory alias fail closed.",
    "intentionality": "NO",
    "mechanism": "The earlier merge kept pathname reads in scripts/evidence_integrity.py. This head ports read_regular into that module and uses it for manifests and listed files.",
    "next_check": "Keep evidence-verifier passing after later repairs.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head for the maintained suite.",
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH when open. Withdrawn after verified repair of the retained-evidence descriptor contract.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@60f342eb279b1b07be08be139e7dbf3f0f88b82b",
      "evidence/moriarty/evidence-verifier.stdout.txt",
      "evidence/moriarty/symlink-probe.stdout.txt"
    ],
    "status": "WITHDRAWN"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "decision_relevance": "Withdrawn after verified repair.",
    "disclosure": "DISCLOSED by the earlier lint failure and later repair.",
    "disposition": "ACCEPTED",
    "id": "F-2",
    "impact": "Guarded lint is silent on this head.",
    "intentionality": "NO",
    "mechanism": "The earlier B023 lint failure remains repaired on this head. Nested prepare() binds worker and report as default arguments.",
    "next_check": "None on this head.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head.",
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open. Withdrawn after verified repair.",
    "sources": [
      "repo:test/release-verify.py#L512-L513@60f342eb279b1b07be08be139e7dbf3f0f88b82b",
      "evidence/moriarty/lint-container.exit.txt"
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
    "mechanism": "The pull request body cites verification receipts for earlier heads and does not report verification of 60f342eb279b1b07be08be139e7dbf3f0f88b82b.",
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
    "decision_relevance": "The signed-path acceptance checks require the guarded suite to pass. This confirmed required repair prevents READY.",
    "disclosure": "DISCLOSED to anyone who runs test/release-verify.py. CI suite shard 4 failed on this head.",
    "disposition": "REQUIRED_REPAIR",
    "id": "F-4",
    "impact": "Guarded test/release-verify.py fails. The signed-identity retention check cannot complete. Complete CI shard 4 fails on the same assertion.",
    "intentionality": "NO",
    "mechanism": "read_regular walks every absolute path component without following symlinks. /work/artifacts is a symlink to /evidence/artifacts. The ARM retention test creates its fixture under /work/artifacts and calls verify() on the unresolved path, which refuses a valid receipt.",
    "next_check": "After R-4, guarded release-verify must exit 0, evidence-verifier must still pass, and symlink manifests and directory aliases must still fail closed.",
    "origin": "INTRODUCED",
    "prevalence": "Observed on the guarded release-verify run and on the path probe. CI shard 4 reproduced the same assertion.",
    "repair": "R-4",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE because the signed-parity suite fails and direct verification of the documented evidence location refuses a valid receipt. It is not HIGH: CLI verification resolves the root and accepts the same fixture, ordinary retained-evidence checks pass, and the refusal rejects valid evidence rather than accepting invalid evidence.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@60f342eb279b1b07be08be139e7dbf3f0f88b82b",
      "repo:scripts/docker-run.py#L477@60f342eb279b1b07be08be139e7dbf3f0f88b82b",
      "repo:test/release-verify.py#L553-L634@60f342eb279b1b07be08be139e7dbf3f0f88b82b",
      "evidence/moriarty/release-verify.stdout.txt",
      "evidence/moriarty/path-probe.stdout.txt",
      "evidence/holmes/ci-shard-4.log"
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
    "proposition": "The shared module now opens path components without following symlinks and reads the inspected descriptor."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-2",
    "limits": "CLI verification of the same location succeeded.",
    "proposition": "Direct verification of a valid receipt under unresolved /work/artifacts succeeds."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-3",
    "limits": "The contaminated first lint run is excluded.",
    "proposition": "Guarded Python lint remains silent on this head."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-4",
    "limits": "One test failed; the suite ran 25 tests.",
    "proposition": "The signed-input harness still passes after the descriptor-read repair."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-5",
    "limits": "Matching digests do not by themselves prove descriptor checks.",
    "proposition": "Ordinary retained-target hash verification still succeeds."
  }
]
```

## Path to READY

```json
[
  "F-4"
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
    "disposition": "PROMOTE",
    "id": "P-1",
    "origin": "M-A-1",
    "rationale": "Keep test/evidence-verifier.py as the maintained acceptance check for descriptor reads.",
    "validation": "EXECUTED; the suite passed on this head."
  },
  {
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-2",
    "origin": "M-A-1",
    "rationale": "The maintained suite already covers symlink manifests and directory aliases.",
    "validation": "EXECUTED; those cases fail closed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "origin": "M-A-6",
    "rationale": "Lint evidence for this head.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "PROMOTE",
    "id": "P-4",
    "origin": "M-A-2",
    "rationale": "test/release-verify.py already expresses the signed-identity publication check and fails on this head.",
    "validation": "EXECUTED; the suite failed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-5",
    "origin": "M-A-7",
    "rationale": "The suite passed.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-6",
    "origin": "M-A-5",
    "rationale": "Ordinary retained-target hashes verified.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-7",
    "origin": "M-A-3",
    "rationale": "After R-4, the maintained ARM check should verify a legitimate receipt, while a directory alias inside an evidence tree still fails closed.",
    "validation": "PROPOSED pending R-4."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-8",
    "origin": "contaminated lint",
    "rationale": "The first lint failure came from an untracked probe file.",
    "validation": "Faulty probe archived."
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
      "M-A-2",
      "M-A-3"
    ],
    "outcome": "CONFIRMED_FINDING for direct verification under /work/artifacts",
    "property": "A valid signed receipt can be verified after the retention checks.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on x86-64."
  },
  {
    "attempts": [
      "M-A-1",
      "M-A-2"
    ],
    "outcome": "Descriptor checks hold; direct signed-receipt verification fails on the artifacts symlink.",
    "property": "Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between inspection and read."
  },
  {
    "attempts": [
      "M-A-4",
      "M-A-5"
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
      "M-A-2",
      "M-A-6"
    ],
    "outcome": "Lint and evidence-verifier passed; release-verify failed.",
    "property": "Guarded lint, evidence-verifier, and release-verify.",
    "row": "Repository conventions",
    "status": "EXERCISED",
    "untested": "Complete hosted CI beyond the observed shard 4 failure."
  }
]
```

## Notes

```json
"Historical decision CHANGES_REQUIRED for F-4 at 60f342eb279b1b07be08be139e7dbf3f0f88b82b. Path to READY is repair R-4 of F-4. F-1 and F-2 are withdrawn after verified repair. F-3 is a LOW follow-up. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The fresh blind code pass of the repair was not performed because no fresh context was available. The pull request head later advanced to dde46345b01596020f065241e6e3113d93272ba5; this case is historical. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
