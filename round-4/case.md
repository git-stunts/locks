<!-- case-input-sha256: 32e7a53668d9a1d5ae08d5eb79cc6bff152c982911e9d1bb60ef643bac17a378 -->

# Case locks-pr-560-daaf089-r4

Decision: READY.

## Case header

```json
{
  "acceptance_criteria": [
    "extend --job J --ttl T --acquisition A renews every live slot record for J that carries acquisition A, in the same snapshot and ref transaction as J's record and path refs, keeping count and acquisition and moving the semaphore generation.",
    "If any matching slot is superseded or expired, the whole renewal is refused with superseded or expired and nothing is written.",
    "The extended reply names the renewed semaphores. A job without slots keeps the previous reply shape.",
    "After with --sem and guarded extend, show --job and sem show report the same new expiry and acquisition.",
    "extend with a different acquisition changes neither the job record nor its slots.",
    "When one slot alone has been superseded, extend refuses and leaves the job record unchanged.",
    "with cleanup still releases the job and its slots after a renewal.",
    "Jobs without semaphore slots keep prior extend behaviour.",
    "The merge of origin/main including #512 leaves the guarded renewal behaviour intact in the committed executable."
  ],
  "audience": "Maintainers deciding the Baker Street merge-gate requirement; operators who renew jobs that hold semaphore slots; callers of the extended reply.",
  "author_overlap": "none: reviewer did not author this pull request",
  "authorized_actions": "Inspect, probe, write case records, file Baker Street evidence, post the case and formal review. Do not merge or push the subject branch.",
  "authorized_tools": "git, python3, gh, file reads, docker-run.py for suites and CLI probes, host assembly comparison.",
  "budget": "Standard review: source inspection of the sealed head, delta from 4c65bc1, bounded Docker probes of renewal behaviour, decision check.",
  "capabilities": {
    "bounded_execution": "available",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: subagent must not spawn additional subagents",
    "remote_operations": "gh authenticated",
    "separate_worktrees": "available"
  },
  "case_id": "locks-pr-560-daaf089-r4",
  "evidence_locations": [
    "sealed review worktree",
    "case store seal directory",
    "https://github.com/git-stunts/locks/pull/560",
    "https://github.com/git-stunts/locks/issues/392"
  ],
  "exclusions": "Repository merge-gate items other than the Baker Street verdict: CI completion, unresolved threads, footprint currency, and fast-tier receipt for the head. Merge authorization. Taskalisk caller changes.",
  "execution": "CLI and suite probes run through python3 scripts/docker-run.py from the sealed worktree. Host inspection of source is permitted. Direct host suite execution is not.",
  "phase": "decision-check",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-560-4c65bc1-r3",
    "reviewed_head": "4c65bc1ddb71132bcffe782f03349b9139ec6ab7"
  },
  "requested_decision": "Whether the sealed head of PR #560 is READY to merge under the Baker Street gate. This is the Baker Street verdict only, not the repository merge gate and not merge authorization.",
  "review_basis": {
    "from_head": "4c65bc1ddb71132bcffe782f03349b9139ec6ab7",
    "method": "DELTA_ANCESTOR",
    "to_head": "daaf0895699cca03a1f4ee42bb5d22cdd8529768"
  },
  "review_series": "github:git-stunts/locks/pull/560",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 4,
  "round_budget": 2,
  "scope": "Guarded extend --acquisition renews a job's semaphore slots under the same acquisition guard as its record and paths. Examine the sealed head after the merge of origin/main that includes #512. Delta from prior Baker Street head 4c65bc1ddb71132bcffe782f03349b9139ec6ab7, plus the contracts, callers, and tests those changes touch, and every prior finding checked anew.",
  "sealed_basis": {
    "base": "15328b91f2394334d2b482e8d0c82850641d50ad",
    "branch": "feat/392-guarded-slot-renewal",
    "dirty_inputs": "none in the review worktree at seal time",
    "head": "daaf0895699cca03a1f4ee42bb5d22cdd8529768",
    "merge_base": "15328b91f2394334d2b482e8d0c82850641d50ad",
    "pr_body_sha256": "fd66e65980d1039db9e9845a5b8f5890dc436e465799856d3cfd778cb76bbed5",
    "pr_title": "Renew weighted semaphore reservations under the job acquisition guard",
    "repository": "github.com/git-stunts/locks",
    "worktree": "detached review worktree at the sealed head"
  },
  "separation": "Labeled sequential passes. Watson first. Prior exposure disclosed. Front office did not author the target.",
  "target": "git-stunts/locks PR #560, branch feat/392-guarded-slot-renewal, sealed head daaf0895699cca03a1f4ee42bb5d22cdd8529768 against origin/main 15328b91f2394334d2b482e8d0c82850641d50ad",
  "tier": "standard",
  "timestamp": "2026-12-12T06:00:00Z",
  "write_directory": "case store for locks-pr-560-daaf089"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 0
- MODERATE: 0
- LOW: 3
- INFORMATIONAL: 1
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

## Rulings

```json
[
  {
    "assessment": "SUPPORTED",
    "claim": "Guarded extend renews matching live slots with the job and paths, keeping count and acquisition and moving generation.",
    "id": "C-1"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "A superseded or expired matching slot refuses the whole renewal and leaves the root unchanged.",
    "id": "C-2"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The extended reply names renewed semaphores, and a job without slots keeps the previous reply shape.",
    "id": "C-3"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "The merge of origin/main including #512 leaves guarded renewal intact in the committed executable.",
    "id": "C-4"
  },
  {
    "assessment": "SUPPORTED",
    "claim": "Prior findings remain repaired at the sealed head.",
    "id": "C-5"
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
  "F-1",
  "F-2",
  "F-3",
  "F-4"
]
```

## Probe triage

```json
[
  {
    "disposition": "ARCHIVE",
    "id": "P-1",
    "rationale": "Custom probes are investigative evidence. Maintained renewal and output-contract suites already express the acceptance contract and passed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-2",
    "rationale": "Expiry-equality and shortening probes are candidates for later maintained cases and are not required for this decision."
  }
]
```

## Coverage matrix

```json
[
  {
    "detail": "renewal.py retry cases recheck expired and superseded after a paused publication.",
    "row": "Polling or retry loops",
    "status": "EXERCISED"
  },
  {
    "detail": "A live slot is refused when expired at the observation clock, including equality.",
    "row": "Saved positive evidence",
    "status": "EXERCISED"
  },
  {
    "detail": "Wrong guard, superseded slot, and matching acquisition were executed against the Bash CLI.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "detail": "extend parser-to-result wiring was executed. This change adds no recovery command.",
    "row": "CLI and recovery commands",
    "status": "EXERCISED"
  },
  {
    "detail": "Renewal and output-contract suites ran in the guarded worker. Host lint was not run.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
[
  "Round 4 exceeds the default round budget of 2. The user explicitly requested reassessment of the new head. The prior Baker Street READY at 4c65bc1 claimed zero open findings. No open CRITICAL or HIGH finding blocked continuation.",
  "Review basis is DELTA_ANCESTOR from 4c65bc1 to daaf089.",
  "Tier is standard because the change persists reservation state and touches safety-critical extend and schema paths.",
  "Fresh blind code pass was not performed because a fresh context was unavailable. That coverage limit remains visible.",
  "Rust preview execution was not performed in this case.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
