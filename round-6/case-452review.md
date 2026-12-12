<!-- case-input-sha256: 92e207c50fb9d7e373e48a5ecc239ad76f1446177562fe44361952159fecdc74 -->

# Case locks-pr-452-dde46345-452review-r3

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
  "author_overlap": "none: reviewer did not author this pull request",
  "authorized_actions": "Inspect the sealed candidate, run bounded probes in scratch space, write case files outside the subject checkout, and file the review to baker-street/pr-452. Do not mutate test/451-signed-parity. Do not merge.",
  "authorized_tools": "git, gh, python3.12, docker via scripts/docker-run.py, file inspection, Baker Street packet and case builders, file_report.py",
  "budget": "Standard-tier sequential delta review. Round 3 exceeds the default round budget of 2 because the head advanced after the sealed examination and filing requires the current head. Continue because no CRITICAL or HIGH finding remains open.",
  "capabilities": "One sequential reviewer context. Continuation of the same agent is available. Separate worktrees exist. Docker linux arm64 is available. GitHub CLI is authenticated as flyingrobots, the pull request author. Fresh independent investigator contexts are not used.",
  "case_id": "locks-pr-452-dde46345-452review-r3",
  "evidence_locations": "sealed copies under the case evidence directory; detached probe worktree of the current head; historical case papers for 60f342e; GitHub pull request 452 metadata",
  "execution": "Review probes run in a separate scratch directory. Repository tests run through the guarded Docker worker. Do not bind-mount the checkout. Network is used only for GitHub filing and already-available remotes. Credentials are not inspected.",
  "phase": "decision",
  "plain": true,
  "prior_case": {
    "case_id": "locks-pr-452-60f342eb-r2",
    "reviewed_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b"
  },
  "requested_decision": "Baker Street verdict for pull request 452. The requested sealed head is 60f342eb279b1b07be08be139e7dbf3f0f88b82b. Filing requires the current head. Do not merge.",
  "review_basis": {
    "from_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "method": "DELTA_ANCESTOR",
    "to_head": "dde46345b01596020f065241e6e3113d93272ba5"
  },
  "review_series": "github:git-stunts/locks/pull/452",
  "reviewer_basis": "SEQUENTIAL_SELF_CHECK",
  "round": 3,
  "round_budget": 2,
  "scope": "DELTA_ANCESTOR from 60f342eb279b1b07be08be139e7dbf3f0f88b82b to dde46345b01596020f065241e6e3113d93272ba5. Examine the fixture-path delta, touched callers and tests, and every prior finding not withdrawn, including repaired findings. The historical examination of 60f342e is retained separately.",
  "sealed_basis": {
    "base": "065f79905beda1e4567f9858295e765f991de83b",
    "branch": "test/451-signed-parity",
    "dirty_inputs": "untracked .graft/ only; not attributed to HEAD",
    "head": "dde46345b01596020f065241e6e3113d93272ba5",
    "merge_base": "065f79905beda1e4567f9858295e765f991de83b",
    "parent": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "pr_body_sha256": "b34e782f6bed1c725c4a4f1b25b8b7c0fc71cd734418b6e0f11b6d5e7dec9770",
    "pr_title": "Verify signed Linux parity candidates before execution",
    "repository": "github.com/git-stunts/locks",
    "requested_head": "60f342eb279b1b07be08be139e7dbf3f0f88b82b",
    "working_tree_head_at_seal": "dde46345b01596020f065241e6e3113d93272ba5"
  },
  "separation": "Labeled sequential passes in one context. Watson first deposition is written before Holmes and Moriarty testimony. Sibling outputs are not isolated by process. Front office did not author the pull request.",
  "target": "git-stunts/locks pull request 452, branch test/451-signed-parity, current head dde46345b01596020f065241e6e3113d93272ba5 after sealed head 60f342eb279b1b07be08be139e7dbf3f0f88b82b advanced",
  "tier": "standard",
  "timestamp": "2026-12-12T06:41:48Z",
  "write_directory": "case store outside the subject checkout"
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
    "proposition": "The shared module keeps descriptor-checked evidence reads from main while retaining evidence_integrity."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED",
      "REPORTED"
    ],
    "id": "C-2",
    "limits": "CI shard 4 later ran 25 tests and printed OK.",
    "proposition": "The maintained ARM retention check can verify a legitimate receipt written for that test, and the complete release-verification suite passes."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-3",
    "limits": "The refusal follows the no-follow walk of a directory symlink component. Resolution and CLI verification succeed. Maintained callers on this head do not require the unresolved call.",
    "proposition": "Direct verification of a valid receipt under an unresolved /work/artifacts path succeeds."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED",
      "REPORTED"
    ],
    "id": "C-4",
    "limits": "CI suite lint-container passed on this head.",
    "proposition": "Guarded Python lint remains silent on this head."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "EXECUTED"
    ],
    "id": "C-5",
    "limits": "Matching digests do not by themselves prove descriptor checks.",
    "proposition": "Ordinary retained-target hash verification still succeeds."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-6",
    "limits": "Native Linux x86-64 CLI parity remains pending and is allowed when retained explicitly.",
    "proposition": "A verified native Linux candidate enters the guarded parity runner at the signed checksum digest, with no rebuild or stripping on this path."
  },
  {
    "assessment": "SUPPORTED",
    "basis": [
      "SOURCE",
      "EXECUTED"
    ],
    "id": "C-7",
    "limits": "The suite uses a Cosign shim.",
    "proposition": "A bad signature, changed binary, wrong source, or unsupported target is refused before the candidate runs."
  },
  {
    "assessment": "REFUTED",
    "basis": [
      "SOURCE"
    ],
    "id": "C-8",
    "limits": "The body also states that required CI gates the merge.",
    "proposition": "The pull request body reports verification of this head."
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
    "origin": "M-A-1",
    "rationale": "Keep test/evidence-verifier.py as the maintained acceptance check for descriptor reads.",
    "validation": "EXECUTED; the suite passed on this head."
  },
  {
    "disposition": "MINIMIZE_THEN_PROMOTE",
    "id": "P-2",
    "origin": "M-A-1",
    "rationale": "The maintained suite already covers symlink manifests and directory aliases.",
    "validation": "EXECUTED; those cases fail closed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-3",
    "origin": "M-A-6",
    "rationale": "Lint evidence for this head.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "PROMOTE",
    "id": "P-4",
    "origin": "M-A-2",
    "rationale": "test/release-verify.py already expresses the signed-identity retention check and passed on this head.",
    "validation": "EXECUTED; the suite passed."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-5",
    "origin": "M-A-7",
    "rationale": "The suite passed.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-6",
    "origin": "M-A-5",
    "rationale": "Ordinary retained-target hashes verified.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-7",
    "origin": "M-A-3",
    "rationale": "The probes record the remaining unresolved-alias refusal and the successful CLI resolution. A maintained test of unresolved library verification through /work/artifacts is not required for this decision.",
    "validation": "EXECUTED."
  },
  {
    "disposition": "ARCHIVE",
    "id": "P-8",
    "origin": "M-A-8",
    "rationale": "The local receipt and the hosted receipt are verification records.",
    "validation": "EXECUTED and REPORTED."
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
      "M-A-2",
      "M-A-3"
    ],
    "outcome": "ARM retention check passed; unresolved /work/artifacts library verification still refuses the alias",
    "property": "A valid signed receipt can be verified after the retention checks.",
    "row": "Saved positive evidence",
    "status": "EXERCISED",
    "untested": "Native successful signed publication on x86-64."
  },
  {
    "attempts": [
      "M-A-1",
      "M-A-2"
    ],
    "outcome": "Descriptor checks hold; ARM retention verification passed on the real artifacts directory.",
    "property": "Descriptor identity checks reject symlink manifests and directory aliases; signed receipt identity can be verified.",
    "row": "Identity, switch, or readiness decisions",
    "status": "EXERCISED",
    "untested": "Concurrent replacement between inspection and read."
  },
  {
    "attempts": [
      "M-A-4",
      "M-A-5"
    ],
    "outcome": "CLI verification of the /work/artifacts fixture succeeded.",
    "property": "CLI verification resolves the root.",
    "row": "CLI and recovery commands",
    "status": "EXERCISED",
    "untested": "No generated recovery command is part of this change."
  },
  {
    "attempts": [
      "M-A-1",
      "M-A-2",
      "M-A-6",
      "M-A-8"
    ],
    "outcome": "Those checks passed. CI shard 4 also ran 25 release-verify tests and printed OK.",
    "property": "Guarded lint, evidence-verifier, release-verify, and fast tier.",
    "row": "Repository conventions",
    "status": "EXERCISED",
    "untested": "Complete hosted CI was still in progress at issue time and remains the merge gate."
  }
]
```

## Notes

```json
"Decision READY at dde46345b01596020f065241e6e3113d93272ba5. The requested sealed head 60f342eb279b1b07be08be139e7dbf3f0f88b82b is historical CHANGES_REQUIRED because F-4 was open there. F-1 and F-2 remain withdrawn after recheck. F-4 is withdrawn after the ARM fixture moved to /evidence/artifacts. F-3 is a LOW follow-up. Direct library verification of an unresolved /work/artifacts path still refuses a valid receipt; that refusal follows the no-follow walk of a directory symlink component. CLI verification resolves --root and succeeds. Production receipt writing resolves the output directory and verifies through the CLI. Host publication verifies staging paths. After the test repair, no maintained caller requires direct verification through the unresolved alias. This remaining refusal is a coverage limit. Native Linux x86-64 CLI parity remains pending and is an allowed coverage limit when retained explicitly. The fresh blind code pass was not performed because no fresh context was available. Complete hosted CI was still in progress and remains the merge gate. A fast-tier pass is feedback and does not substitute for complete CI. Round 3 exceeds the default round budget of 2 because the head advanced after the sealed examination and filing requires the current head. No CRITICAL or HIGH finding remains open. Checker basis: SEQUENTIAL_SELF_CHECK. Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change. Do not merge from this review."
```

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
