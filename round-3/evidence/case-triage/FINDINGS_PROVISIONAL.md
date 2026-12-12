<!-- case-input-sha256: ec6defde593199300a0db87a3791580f2b846961ebf4a9c23da931dbf858504b -->

# Provisional findings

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
