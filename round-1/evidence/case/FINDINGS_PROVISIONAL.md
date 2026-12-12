<!-- case-input-sha256: 78588927f81396e17c7da5c67c5df492a2593797bb7b1fdec62b87e8804d7ea3 -->

# Provisional findings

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
