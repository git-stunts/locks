<!-- case-input-sha256: fe4f506ed0a871c99797d6cda40374a51ed04471116bee0b01faf4194e59879d -->

# Provisional findings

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
