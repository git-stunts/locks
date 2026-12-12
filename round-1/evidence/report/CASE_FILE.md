<!-- case-input-sha256: 7b78d064b8013d63e39b180fe5530b2796bd512bb0e0582446a394a8088b9eb6 -->

# Case pr-547-7aa8dc1-r1

Decision: READY.

## Case header

```json
{
  "acceptance_criteria": [
    "A command run by Bash git locks with receives the caller's exported caller_shellopts and W_CALLER_SHELLOPTS values intact.",
    "The wrapper does not assign caller_shellopts or W_CALLER_SHELLOPTS, so an exported application value survives and an absent variable stays absent.",
    "The option snapshot is carried as a positional argument: the prelude injects it into with argv, cmd_with seeds the command array, and the command shell restores nounset and pipefail from $1 when SHELLOPTS is exported, then shifts the snapshot away.",
    "The wrapped command receives its original arguments after the snapshot is removed.",
    "Caller nounset, pipefail, monitor, and terminal handoff behavior remain as previously specified.",
    "The merge of origin/main keeps main's launcher diagnostics.",
    "The committed bin/git-locks matches the assembled library sources.",
    "Lifecycle coverage exercises distinct exported sentinels and absent application variables, with SHELLOPTS exported and unexported.",
    "The Baker Street verdict is READY before the head is merge-ready. Repository merge-gate items observed during this examination are recorded and do not replace that verdict."
  ],
  "audience": "Maintainers deciding merge readiness; callers of git locks with whose exported environment includes caller_shellopts or W_CALLER_SHELLOPTS; operators who rely on launcher diagnostics.",
  "author_overlap": "PR author login flyingrobots; filing account is flyingrobots. Front office did not author the sealed commits in this examination.",
  "authorized_actions": "Inspect, write case records, file Baker Street evidence, post the case and formal review. Do not merge or push the subject branch.",
  "authorized_tools": "git, python3, gh, file reads, bash -n, scripts/build.sh in scratch.",
  "budget": "Triage: source inspection of the sealed head, touched contracts, callers, tests, and recorded receipts. Stop when the scoped decision is supported.",
  "capabilities": {
    "bounded_execution": "available",
    "continuation": "same agent sequential passes",
    "fresh_contexts": "unavailable: subagent must not spawn additional subagents",
    "remote_operations": "gh authenticated as flyingrobots",
    "separate_worktrees": "available"
  },
  "case_id": "pr-547-7aa8dc1-r1",
  "evidence_locations": [
    "review worktree at the sealed head",
    "case store seal directory",
    "https://github.com/git-stunts/locks/pull/547",
    "https://github.com/git-stunts/locks/issues/546"
  ],
  "exclusions": "Merge authorization. Suites are not executed in this triage. Watson, Moriarty, recall, and probe triage are not performed. Prior reviews of earlier heads are historical and are not treated as current-head evidence.",
  "execution": "Triage source inspection only. Direct host suite execution is not used. Assembly comparison and bash -n run in scratch. Needed experiments remain unresolved work if inspection cannot support the decision.",
  "phase": "decision-check",
  "plain": true,
  "preference_preparation": {
    "bakerstreetrc": "absent at the subject worktree root",
    "command": "python3 -m scripts.prepare_header --header header-input.json --repository locks-wt-547 --case-root baker-street --plain --tier triage",
    "observed": "plain true, tier triage, write_directory the requested case store",
    "python": "3.13.15; system python3 3.9.6 cannot import TypeGuard"
  },
  "prior_case": "NONE",
  "requested_decision": "Merge readiness of the current head 7aa8dc166498c1867a7a2e4e280dc05f882799bd. The Baker Street verdict is one merge-gate requirement. Merge authorization is excluded.",
  "review_basis": "FULL",
  "review_series": "github:git-stunts/locks/pull/547",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 1,
  "scope": "FULL examination of PR #547 at 7aa8dc166498c1867a7a2e4e280dc05f882799bd against origin/main 0d972c3790107d43e33c7fcbca9e58d2f72552f9. Examine the six changed files, the wrapper option-snapshot path, command lookup and launcher diagnostics, application-variable preservation, assembled bin/git-locks, and the lifecycle tests that cover exported and absent application variables.",
  "sealed_basis": {
    "base": "0d972c3790107d43e33c7fcbca9e58d2f72552f9",
    "branch": "fix/wrapper-application-environment",
    "dirty_inputs": "untracked .graft/logs/mcp-runtime.ndjson sha256 b64aed1598ddc74660577b1ed5f09d0cb3ea24e25dec9c718f64f48bdc13a5bc, not attributed to HEAD",
    "head": "7aa8dc166498c1867a7a2e4e280dc05f882799bd",
    "merge_base": "0d972c3790107d43e33c7fcbca9e58d2f72552f9",
    "parents": "93e40df05b126173d39d0f3c19d146d32209b93b",
    "pr_body_sha256": "38ee0518b7bd94eb662e37d1c425ad5fe59128fb13b031f361e9944dca868257",
    "pr_title": "Preserve application variables across wrapper option restoration",
    "repository": "github.com/git-stunts/locks",
    "tree": "6038a8a2944ed1d2de5cf51c251b632c3e5020e7",
    "worktree": "locks-wt-547 at the sealed head"
  },
  "separation": "Triage Holmes pass in the front-office context. Fresh contexts unavailable. Front office did not author the sealed commits in this examination. Sequential pass has seen the request context, including the author's merge notes.",
  "target": "git-stunts/locks PR #547, branch fix/wrapper-application-environment, sealed head 7aa8dc166498c1867a7a2e4e280dc05f882799bd against origin/main 0d972c3790107d43e33c7fcbca9e58d2f72552f9",
  "tier": "triage",
  "timestamp": "2026-12-12T07:39:00Z",
  "write_directory": "case store for pr-547-7aa8dc1"
}
```

## Findings reckoning

- CRITICAL: 0
- HIGH: 0
- MODERATE: 0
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
      "SOURCE"
    ],
    "disposition": "FOLLOW_UP",
    "id": "F-1",
    "impact": "A maintainer reading the pull request body for current-head verification uses receipts and reviews for earlier heads and may treat stale evidence as current.",
    "mechanism": "The pull request body cites receipts and reviews for earlier heads, including 90c3550772680dc35b98d5d272600ecd33a82959 and 725c8d5a1fd56d86df1740adf726f166f05e983e, and does not cite verification for 7aa8dc166498c1867a7a2e4e280dc05f882799bd.",
    "notes": "Raised as H-F-1. The body names the earlier SHAs. This does not violate the wrapper contract and does not prevent scoped READY.",
    "origin": "PRE_EXISTING",
    "severity": "LOW",
    "sources": [
      "seal/pr-body.txt",
      "https://github.com/git-stunts/locks/pull/547"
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
    "from": "H-C-1",
    "id": "C-1",
    "ruling": "The sealed head does not assign W_CALLER_SHELLOPTS or caller_shellopts in the wrapper path."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-2",
    "id": "C-2",
    "ruling": "Exported application values of those names survive, and absent variables stay absent, on the inspected path. Suite execution in this case was not performed; the worktree transcript is REPORTED."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-3",
    "id": "C-3",
    "ruling": "The snapshot travels as a positional argument from prelude injection through restoration from $1 and the following shift."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-4",
    "id": "C-4",
    "ruling": "The wrapped command receives its original arguments after the snapshot is removed."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-5",
    "id": "C-5",
    "ruling": "nounset and pipefail restoration still depends on exported SHELLOPTS and now reads the snapshot from $1."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-6",
    "id": "C-6",
    "ruling": "Launcher diagnostics match origin/main after accounting for $2 naming the command while $1 remains the snapshot."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-7",
    "id": "C-7",
    "ruling": "The committed bin/git-locks matches the assembled library sources."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-8",
    "id": "C-8",
    "ruling": "merge-tree against origin/main succeeds, and diff --check reports no whitespace errors."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-9",
    "id": "C-9",
    "ruling": "The merge commit bound caller_shellopts; the sealed head restores from the positional snapshot without that bind."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-10",
    "id": "C-10",
    "ruling": "Issue 546 acceptance is addressed by the helper assertions, registered cases, and regenerated CLI."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-11",
    "id": "C-11",
    "ruling": "The pull request body cites earlier heads. Recorded as F-1 FOLLOW_UP."
  },
  {
    "assessment": "SUPPORTED",
    "from": "H-C-12",
    "id": "C-12",
    "ruling": "CI, fast-tier receipt, and Footprint freshness are merge-gate observations. They do not replace the Baker Street verdict."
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
  "F-1"
]
```

## Probe triage

```json
[
  {
    "disposition": "PROMOTE",
    "id": "P-1",
    "intended_contract": "Wrapped command stdout matches direct Bash for caller_shellopts and W_CALLER_SHELLOPTS, including absent variables.",
    "originating": "maintained lifecycle cases for exported and unset application variables",
    "rationale": "The cases already live in test/wrapper-lifecycle.py and compare wrapped stdout to direct Bash.",
    "remaining": "Current-head complete-tier CI remains the merge gate.",
    "validation": "PROPOSED as already maintained. This case inspected the oracle and did not execute or mutate it."
  }
]
```

## Coverage matrix

```json
[
  {
    "attempts": [],
    "outcome": "NOT_EXERCISED as a live poll; source inspection only",
    "reason": "The changed behavior is argv identity and option restoration. Existing wrapper wait loops were not the subject of this change.",
    "row": "Polling or retry loops",
    "status": "INAPPLICABLE"
  },
  {
    "attempts": [
      "H-C-3",
      "H-C-5"
    ],
    "outcome": "SOURCE support for restoration from $1",
    "reason": "The option snapshot is saved caller state. Source inspection traced capture, handoff, restoration, and shift. Live restoration was not executed in this case.",
    "row": "Saved positive evidence",
    "status": "EXERCISED"
  },
  {
    "attempts": [
      "H-C-1",
      "H-C-2"
    ],
    "outcome": "SOURCE support; suite transcript REPORTED",
    "reason": "Application-variable identity is the acceptance contract. Source inspection found no assignment to the two names. The maintained oracle compares wrapped and direct output.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED"
  },
  {
    "reason": "The change does not generate recovery commands.",
    "row": "CLI and recovery commands",
    "status": "INAPPLICABLE"
  },
  {
    "attempts": [
      "H-C-7"
    ],
    "outcome": "assembled CLI matches; bash -n exit 0",
    "reason": "Assembly identity, bash -n, and tests-as-spec inspection were performed. Host lint of the sealed commit was not re-run in this case.",
    "row": "Repository conventions",
    "status": "EXERCISED"
  }
]
```

## Notes

```json
[
  "Decision: READY for the Baker Street verdict at 7aa8dc166498c1867a7a2e4e280dc05f882799bd.",
  "The wrapper preserves exported caller_shellopts and W_CALLER_SHELLOPTS by carrying the option snapshot as a positional argument and never binding those names.",
  "The head is not merge-ready while lint-and-test is incomplete, a current-head fast-tier receipt is unobserved, and the Footprint comment is stale.",
  "Watson, Moriarty, recall, and probe triage were not performed.",
  "The fresh blind code pass was not performed because no fresh context was available. Sequential inspection saw the request notes.",
  "Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change."
]
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
