<!-- case-input-sha256: 52e94db077979ec6d3f46ebadecd5128ad5becc13a034bdfa5013ac57efa52e9 -->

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
