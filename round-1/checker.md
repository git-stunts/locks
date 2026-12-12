# Decision check

Case: pr-547-7aa8dc1-r1
Reviewer basis: SEQUENTIAL_SELF_CHECK
Prior exposure: The checker is the same front-office context that commissioned Holmes, read the request notes, and drafted the case.
Author overlap: PR author login flyingrobots; filing account flyingrobots. The checker did not author the sealed commits in this examination.
Manner: plain
Draft decision examined: READY
Draft papers: papers/CASE_FILE.md edition 7b78d064b8013d63e39b180fe5530b2796bd512bb0e0582446a394a8088b9eb6

## Checked items

### Decision obligations

C-1 HOLDS. Prelude lines 48-51 inject the snapshot and do not assign W_CALLER_SHELLOPTS. `git grep` of HEAD in bin and lib found no assignment to caller_shellopts or W_CALLER_SHELLOPTS.

C-2 HOLDS for the inspected path. Absence of those assignments supports inheritance of exported values. The lifecycle helper asserts exact application output. This case did not execute the suite. The worktree transcript reports 97 passed and 0 failed, and does not name the commit. That limit is disclosed and does not leave the contract unsupported by source.

C-3 HOLDS. cmd_with seeds command with $1. The command shell shifts twice, restores from $1, then shifts. Assembled bin/git-locks matches those lines.

C-4 HOLDS. After the final shift, "$@" is the original command argv. A command array of length 1 is usage.

C-5 HOLDS. Restoration still runs only when SHELLOPTS is exported, and now reads $1.

C-6 HOLDS. Normalized diagnostic regions of HEAD and origin/main are equal. Lookup uses $2 so the diagnostic names the command.

C-7 HOLDS. Scratch assembly matched committed bin/git-locks. bash -n exited 0.

C-8 HOLDS. merge-tree and diff --check succeeded. HEAD remained 7aa8dc166498c1867a7a2e4e280dc05f882799bd at recheck.

C-9 HOLDS. Merge commit 93e40df assigned caller_shellopts="$1". The sealed head does not.

C-10 HOLDS. Issue 546 acceptance is addressed by the helper, registered cases, and regenerated CLI.

C-12 HOLDS as a merge-gate observation. CI was incomplete at inspection and remained incomplete at recheck. That does not change the Baker Street verdict under the recorded acceptance criteria.

### Material reassurances

The reassurance that application variables survive holds for the two named variables on the public `with` path. It does not claim that every environment name is audited.

The reassurance that launcher diagnostics were kept holds as a source comparison against origin/main.

The reassurance that READY is the Baker Street verdict, while merge-gate items remain, matches the recorded acceptance criteria and prior merge-readiness practice for this repository.

### Required repairs

None. F-1 is CONFIRMED LOW FOLLOW_UP. Its impact is a possible stale reading of the pull request body. The body names the earlier SHAs. That does not meet a required-repair bar for this scoped decision. The adverse-consequence rule was applied: FOLLOW_UP is appropriate for a confirmed LOW documentation freshness item that does not violate the wrapper contract.

### Probe dispositions

P-1 PROMOTE HOLDS as a maintained-test destination. The oracle compares wrapped stdout to direct Bash for the named variables. This case did not mutate the test. Validation remains inspection of the maintained oracle, not a new graduation.

### Coverage

Stateful rows are recorded. Polling is inapplicable to the changed argv path. Saved snapshot state and application-variable identity were examined from source. CLI recovery is inapplicable. Repository conventions were checked by assembly identity and bash -n.

The fresh blind code pass was not performed. Fresh contexts were unavailable. That coverage limit stays visible.

Triage omitted Watson, Moriarty, recall, and probe execution. Those omissions are disclosed.

### Decision

READY HOLDS for the Baker Street verdict at the sealed head. No open CRITICAL or HIGH finding exists. No REQUIRED_REPAIR or INVESTIGATE obligation exists. F-1 remains a batched follow-up below HIGH.

The head is not merge-ready while complete-tier CI is incomplete, a current-head fast-tier receipt is unobserved, and the Footprint comment is stale. Those items remain outside this verdict.

## Recommendation

Issue as drafted.

## Sampled claims

Cross-examination was not assigned. No seeded sample was taken.
