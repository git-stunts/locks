<!-- case-input-sha256: 92e207c50fb9d7e373e48a5ecc239ad76f1446177562fe44361952159fecdc74 -->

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
    "disclosure": "DISCLOSED by the restore commit message.",
    "disposition": "ACCEPTED",
    "id": "F-1",
    "impact": "Descriptor-checked reads remain present. A symlink manifest and a directory alias fail closed.",
    "intentionality": "NO",
    "mechanism": "The earlier merge kept pathname reads in scripts/evidence_integrity.py. Head 60f342e restored read_regular, and the current head leaves that reader unchanged.",
    "next_check": "Keep evidence-verifier passing after later repairs.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head for the maintained suite.",
    "repair": "R-1",
    "severity": "HIGH",
    "severity_rationale": "HIGH when open. Withdrawn after verified repair of the retained-evidence descriptor contract.",
    "sources": [
      "repo:scripts/evidence_integrity.py#L65-L92@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/moriarty/evidence-verifier.stdout.txt",
      "evidence/moriarty/symlink-probe.stdout.txt",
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
    "decision_relevance": "Withdrawn after verified repair.",
    "disclosure": "DISCLOSED by the earlier lint failure and later repair.",
    "disposition": "ACCEPTED",
    "id": "F-2",
    "impact": "Guarded lint is silent on this head.",
    "intentionality": "NO",
    "mechanism": "Nested prepare() binds worker and report as default arguments. Guarded lint remains silent.",
    "next_check": "Keep lint-container passing.",
    "origin": "INTRODUCED",
    "prevalence": "Not reproduced on this head.",
    "repair": "R-2",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open. Withdrawn after verified repair.",
    "sources": [
      "repo:test/release-verify.py#L512-L513@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/moriarty/lint-container.exit.txt"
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
      "EXECUTED",
      "REPORTED"
    ],
    "decision_relevance": "Withdrawn after verified repair. It does not remain an open obligation.",
    "disclosure": "DISCLOSED by the fixture comment.",
    "disposition": "ACCEPTED",
    "id": "F-4",
    "impact": "The maintained ARM retention check now verifies a legitimate receipt. Guarded release-verify exits 0. Evidence-verifier still exits 0. Symlink manifests and directory aliases still fail closed.",
    "intentionality": "NO",
    "mechanism": "At 60f342e, read_regular refused the worker /work/artifacts symlink, and the ARM retention test called verify() on that unresolved path. The current head creates that fixture under /evidence/artifacts.",
    "next_check": "Keep guarded release-verify.py passing and keep evidence-verifier.py passing.",
    "origin": "INTRODUCED",
    "prevalence": "Reproduced at 60f342e. Not reproduced at dde46345.",
    "repair": "R-4",
    "severity": "MODERATE",
    "severity_rationale": "MODERATE when open because the complete-tier suite failed. Withdrawn after the fixture-path repair and passing checks.",
    "sources": [
      "repo:test/release-verify.py#L553-L555@dde46345b01596020f065241e6e3113d93272ba5",
      "evidence/moriarty/release-verify.stdout.txt",
      "evidence/moriarty/path-probe.stdout.txt",
      "evidence/holmes/ci-shard-4.log"
    ],
    "status": "WITHDRAWN"
  }
]
```
