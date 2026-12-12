<!-- case-input-sha256: 761698679ba61790c834ea4e68107615623933f7e0bf99e8f82ee010f472844b -->

# Provisional findings

## Findings

```json
[
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-1",
    "mechanism": "A nested ruff.toml can ignore rules for files in that directory without a root reason comment.",
    "notes": "Current tree tracks only root ruff.toml. The stated guard is that file. Residual path, not a current contract violation.",
    "severity": "LOW",
    "sources": [
      "repo:test/test-shards.py#L397-L456@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-nested-config.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-2",
    "mechanism": "Inline and file-level noqa suppressions are not checked for the documented reason suffix.",
    "notes": "The noqa-reason rule predates this change. Current tracked noqa lines include the documented separator.",
    "severity": "LOW",
    "sources": [
      "repo:CONTRIBUTING.md#L5@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-noqa.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "mechanism": "After extend carries a reason for the key, ignores in the extended file are not checked.",
    "notes": "The contributor guide requires the extend key itself to name that key in its reason comment.",
    "severity": "LOW",
    "sources": [
      "repo:CONTRIBUTING.md#L5@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20",
      "evidence/moriarty/ruff-extend.txt"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-4",
    "mechanism": "Ruff's default gitignore handling can exclude Python files from lint without a ruff.toml reason.",
    "notes": "The stated guard is ruff.toml exclusions. Current gitignore does not hide tracked Python sources.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/ruff-gitignore.txt",
      "repo:.gitignore@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-5",
    "mechanism": "A root .ruff.toml can configure ignores while the checker reads only ruff.toml.",
    "notes": "No .ruff.toml is tracked at this head.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/ruff-hidden-config.txt",
      "repo:test/test-shards.py#L484@54fd3c1f2978e82e1a8f5494aa0dd0eb2d318b20"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-6",
    "mechanism": "A matching reason comment anywhere in ruff.toml satisfies the checker.",
    "notes": "The reason is still present in the file. No adverse consequence requiring repair.",
    "severity": "INFORMATIONAL",
    "sources": [
      "evidence/holmes/probe-policy-results.json"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-7",
    "mechanism": "The pull-request description cites verification for an earlier head.",
    "notes": "This decision examines the sealed code. Receipt currency is a separate merge-gate item.",
    "severity": "INFORMATIONAL",
    "sources": [
      "seal/pr-body.txt"
    ],
    "status": "CONFIRMED"
  }
]
```
