<!-- case-input-sha256: 32e7a53668d9a1d5ae08d5eb79cc6bff152c982911e9d1bb60ef643bac17a378 -->

# Provisional findings

## Findings

```json
[
  {
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "decision_relevance": "Issue #392 names the extend command reference and the changelog. The usage table carries the rule. This does not prevent the scoped decision.",
    "disposition": "FOLLOW_UP",
    "id": "F-1",
    "impact": "An operator who reads only help does not see the slot rule. The usage command table states that guarded renewal updates paths and slots together and that a superseded or expired slot refuses the whole renewal.",
    "mechanism": "Command help for extend describes expiry, paths, and family, and does not mention semaphore-slot renewal or slot refusal.",
    "severity": "LOW",
    "sources": [
      "repo:lib/000-prelude.sh#L93-L96@daaf0895699cca03a1f4ee42bb5d22cdd8529768",
      "evidence/moriarty/probe-renewal.log",
      "repo:docs/usage.md#L189@daaf0895699cca03a1f4ee42bb5d22cdd8529768"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "decision_relevance": "The issue requires refusal when a slot is superseded. The observed refusal matches that rule. Optional documentation can name the separately acquired case.",
    "disposition": "FOLLOW_UP",
    "id": "F-2",
    "impact": "A caller who claims a job and then acquires a slot for that job name cannot renew the job with --acquisition while that slot remains. The refusal is superseded and the root is unchanged. with --sem shares one acquisition and is the acceptance path.",
    "mechanism": "A slot created by sem acquire for a claimed job carries its own acquisition, so guarded extend refuses superseded and writes nothing.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/probe-renewal.log",
      "repo:lib/140-extend.sh#L50-L53@daaf0895699cca03a1f4ee42bb5d22cdd8529768",
      "repo:lib/170-semaphores.sh#L170-L173@daaf0895699cca03a1f4ee42bb5d22cdd8529768"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "EXECUTED",
      "SOURCE"
    ],
    "decision_relevance": "The acceptance cases renew the same with acquisition. Leftover-slot guidance is optional follow-up and does not prevent this decision.",
    "disposition": "FOLLOW_UP",
    "id": "F-3",
    "impact": "The replacement acquisition is live. Guarded extend refuses superseded and leaves the root unchanged. Unguarded extend of the replacement succeeded. Unique job names are the documented practice.",
    "mechanism": "Release of a job leaves its semaphore slot. A later claim of the same job name is refused by guarded extend while that leftover slot remains.",
    "severity": "LOW",
    "sources": [
      "evidence/moriarty/probe-renewal.log",
      "repo:lib/140-extend.sh#L46-L53@daaf0895699cca03a1f4ee42bb5d22cdd8529768"
    ],
    "status": "CONFIRMED"
  },
  {
    "basis": [
      "SOURCE"
    ],
    "decision_relevance": "Receipt currency is outside the Baker Street verdict. The stale citation does not change the sealed behavior.",
    "disposition": "FOLLOW_UP",
    "id": "F-4",
    "impact": "A reader of the body sees receipts for earlier heads. This examination covers the sealed head directly.",
    "mechanism": "The pull request body cites verification for earlier heads 79c288e and 4c65bc1.",
    "severity": "INFORMATIONAL",
    "sources": [
      "seal/pr-body.txt"
    ],
    "status": "CONFIRMED"
  }
]
```
