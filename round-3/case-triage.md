<!-- case-input-sha256: ec6defde593199300a0db87a3791580f2b846961ebf4a9c23da931dbf858504b -->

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
  "budget": "Holmes sequential triage of the current sealed head. Source inspection plus bounded guarded checks needed to reassess the prior required repair. Stop when the scoped decision is supported or remaining obligations are recorded.",
  "capabilities": "One sequential reviewer context. Continuation of the same agent is available. Separate worktrees exist. Docker 29.8.2 linux aarch64 is available. GitHub CLI is authenticated as flyingrobots, the pull request author. Fresh independent investigator contexts are not used; labeled sequential passes are used instead. This agent cannot spawn additional subagents.",
  "case_id": "locks-pr-452-dde46345-r3",
  "evidence_locations": "Sealed subject worktree at the recorded head; scratch clone under the case directory; prior case papers for 60f342eb and 60970ed3; GitHub pull request 452 metadata.",
  "execution": "Review probes run in a separate scratch directory. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected. The machine instructions name no host git-locks store, so no host Docker lock was taken. Guarded image sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a. NetworkMode none. No host mounts.",
  "phase": "decision",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-452-60f342eb-r2",
    "reviewed_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b"
  },
  "requested_decision": "Merge readiness of PR 452 at the sealed head. Do not merge.",
  "review_basis": {
    "from_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "method": "DELTA_ANCESTOR",
    "to_head": "dde46345b01596020f065241e6e3113d93272ba5"
  },
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 3,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR reassessment from 60f342eb279b1b07be08be139e7dbf3f0f88b82b to dde46345b01596020f065241e6e3113d93272ba5. Examine the changed hunks in test/release-verify.py, the contracts, callers, and tests they touch, and every prior finding not WITHDRAWN, including repaired findings checked anew at the candidate. Include signed Linux parity admission as surrounding contract. Exclude native macOS terminal execution, building or publishing new release assets, changing CI routing, and deciding the full parity verdict.",
  "sealed_basis": {
    "base": "065f79905beda1e4567f9858295e765f991de83b",
    "dirty_untracked": [
      {
        "bytes": 10444,
        "note": "Untracked worktree log at seal; ignored for review; not attributed to HEAD",
        "path": ".graft/logs/mcp-runtime.ndjson",
        "sha256": "b9247a036558d582bab637444da62f04d0631ccf56813cee5424a2eacd1ca3a4"
      }
    ],
    "head": "dde46345b01596020f065241e6e3113d93272ba5",
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "parent": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "repository": "git-stunts/locks",
    "tree": "47a13fc794f5383bac9d8b6918aeb54d9bc4705c",
    "worktree": "locks-wt-452"
  },
  "separation": "Labeled sequential Holmes pass in one context. Watson and Moriarty are not commissioned. This reassessment follows earlier examinations of ancestor heads. Sibling outputs are not isolated by process. Front office did not author the pull request.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, sealed head dde46345b01596020f065241e6e3113d93272ba5",
  "tier": "triage",
  "timestamp": "2026-12-12T06:44:40Z",
  "write_directory": "~/.grok/baker-street/pr-452-dde46345"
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
    "mechanism": "The merge had kept pathname reads in scripts/evidence_integrity.py. The descriptor-read repair remains present: read_regular opens path components without following symlinks and reads the inspected descriptor.",
    "next_check": "Keep evidence-verifier passing after later repairs.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head for the maintained suite.",
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH when open. Withdrawn after verified repair of the retained-evidence descriptor contract, checked anew on this head.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/holmes/evidence-verifier.stdout.txt",
      "evidence/holmes/artifacts-path-probe.stdout.txt"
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
    "impact": "Guarded Python lint and CI lint passed.",
    "intentionality": "NO",
    "mechanism": "The earlier B023 lint failure remains repaired on this head.",
    "next_check": "None on this head.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head.",
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open. Withdrawn after verified repair, checked anew on this head.",
    "sources": [
      "evidence/holmes/lint-python.exit.txt",
      "CI suite (lint-container) succeeded on this head"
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
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation.",
    "disclosure": "DISCLOSED by the repair commit message and the fixture comment.",
    "disposition": "ACCEPTED",
    "id": "F-4",
    "impact": "The signed-parity suite now passes. Direct verification of a valid receipt under the real artifacts directory succeeds. Directory aliases inside that tree still fail closed.",
    "intentionality": "NO",
    "mechanism": "read_regular walks every absolute path component without following symlinks. /work/artifacts is a symlink to /evidence/artifacts. Direct verify of a receipt under that path still refuses a valid receipt. The prior suite failure came from TemporaryDirectory(dir='/work/artifacts') followed by direct verify. This head creates that fixture under /evidence/artifacts.",
    "next_check": "Keep guarded release-verify exiting 0, keep evidence-verifier passing, and keep directory aliases failing closed.",
    "origin": "INTRODUCED",
    "prevalence": "The earlier suite failure is not reproduced on this head.",
    "repair": "R-4",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open. Withdrawn after verified repair of the suite failure. The remaining symlink refusal is the directory-symlink contract.",
    "sources": [
      "repo:test/release-verify.py#L553-L555@dde46345b01596020f065241e6e3113d93272ba5",
      "repo:scripts/evidence_integrity.py#L65-L92@dde46345b01596020f065241e6e3113d93272ba5",
      "repo:scripts/docker-run.py#L476-L477@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/holmes/release-verify.stdout.txt",
      "evidence/holmes/arm-worker.stdout.txt",
      "evidence/holmes/artifacts-path-probe.stdout.txt"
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
    "limits": "CLI verification of the same location succeeded because the CLI resolves the root. The refusal is the directory-symlink contract.",
    "proposition": "Direct verification of a valid receipt under /work/artifacts succeeds."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-3",
    "limits": "The probe used a synthetic receipt.",
    "proposition": "Direct verification of a valid receipt under /evidence/artifacts succeeds, and a directory alias inside that tree is refused."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-4",
    "limits": "The suite ran 25 tests on the guarded ARM worker.",
    "proposition": "The signed-input harness passes after the fixture path repair."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED",
      "REPORTED"
    ],
    "id": "C-5",
    "limits": "None beyond the observed lint runs.",
    "proposition": "Guarded Python lint remains silent on this head."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-6",
    "limits": "An external direct caller of an unresolved /work/artifacts path would still be refused.",
    "proposition": "Production signed-parity callers resolve the evidence root or verify the host staging copy."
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
    "disposition": "PROMOTE",
    "id": "P-1",
    "origin": "H-C-1",
    "rationale": "Keep test/evidence-verifier.py as the maintained acceptance check for descriptor reads.",
    "validation": "EXECUTED; the suite passed on this head with 53 checks."
  },
  {
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-2",
    "origin": "H-C-7",
    "rationale": "The maintained suite already covers symlink manifests and directory aliases.",
    "validation": "EXECUTED; those cases still fail closed, and the path probe refused a directory alias inside /evidence/artifacts."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "origin": "H-C-5",
    "rationale": "Lint evidence for this head.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "PROMOTE",
    "id": "P-4",
    "origin": "H-C-4",
    "rationale": "test/release-verify.py already expresses the signed-identity publication check and passes on this head.",
    "validation": "EXECUTED; the suite reported 25 tests OK."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-5",
    "origin": "H-C-2",
    "rationale": "The artifacts-path probe is investigative evidence for symlink refusal, resolved verification, CLI verification, real-directory verification, and directory-alias refusal.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "PROMOTE",
    "id": "P-6",
    "origin": "H-C-4",
    "rationale": "test_arm_worker_retains_signed_identity_on_refusal is the maintained check that failed on the prior head and passes on this head.",
    "validation": "EXECUTED; the focused test reported OK."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-7",
    "origin": "prior P-7",
    "rationale": "A maintained check that requires direct verification under /work/artifacts to succeed would contradict the directory-symlink refusal contract. The maintained suite now verifies under the real artifacts directory, and directory aliases still fail closed.",
    "validation": "EXECUTED through the path probe and the repaired maintained suite."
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
      "P-4",
      "P-5",
      "P-6"
    ],
    "outcome": "Direct verification under /evidence/artifacts succeeded; the repaired ARM fixture retained the signed identity on refusal.",
    "property": "A valid signed receipt can be verified after publication checks.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on x86-64."
  },
  {
    "attempts": [
      "P-1",
      "P-2",
      "P-5"
    ],
    "outcome": "Descriptor checks hold; directory aliases fail closed; direct verification under the real artifacts directory succeeds.",
    "property": "Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified on a path without directory symlinks.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between inspection and read."
  },
  {
    "attempts": [
      "P-5"
    ],
    "outcome": "CLI verification of the /work/artifacts fixture succeeded.",
    "property": "CLI verification resolves the root.",
    "row": "CLI and recovery commands",
    "status": "EXERCISED",
    "untested": "No generated recovery command is part of this change."
  },
  {
    "attempts": [
      "P-1",
      "P-3",
      "P-4"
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
"Decision READY for merge consideration of the sealed head. No unresolved acceptance obligation remains within the examined scope. F-1, F-2, and F-4 are withdrawn after verified repair. F-3 is a LOW follow-up. Path to READY is empty. Round 3 exceeds the default round budget of 2. The prior case for 60f342eb279b1b07be08be139e7dbf3f0f88b82b had no open CRITICAL or HIGH finding: F-1 HIGH was WITHDRAWN, and F-4 was MODERATE REQUIRED_REPAIR. The user explicitly authorized this reassessment of the new tip. Watson, Moriarty, recall, and probe triage were not performed. The fresh blind code pass was not performed because no fresh context was available. Native Linux x86-64 CLI parity remains pending and is retained explicitly in the pull request body. Complete hosted CI was not awaited. A fast-tier receipt for this head was not required for this scoped Baker Street decision. Prior READY for 60f342eb279b1b07be08be139e7dbf3f0f88b82b, if any, is superseded. Untracked .graft/ output was not attributed to HEAD. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
