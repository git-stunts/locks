---
schema: "git-locks-decision/1"
id: "merge-review"
status: "proposed"
decider: "James Ross"
task: "GL-023"
issue: "https://github.com/git-stunts/locks/issues/92"
created: "2026-12-07"
baseline_commit: "e0ef589f72d08cf9bcbbbab8373abdd0712a7bfc"
---

# Merge review for Git Locks

## Proposed decision

Every pull request into `main` carries the author's review, the successful complete CI result, and a record of how findings were resolved. A change to a safety-critical path also requires an independent review and a human code-owner approval. James Ross decides this policy. On acceptance, record the date and link to his decision here. [#141](https://github.com/git-stunts/locks/issues/141) owns enforcement and has its own authorization for repository settings.

Git Locks can grant conflicting reservations or let a command keep running after losing one if a change crosses the wrong boundary. Tests exercise named schedules and failure modes. A second reviewer checks which behavior they actually prove and which remains untested. Requiring a second reviewer for those paths adds a scheduling dependency. Keeping ordinary changes on a lighter review path preserves a workable solo workflow for fixes outside those paths. If a safety-critical PR has no eligible human approver, it waits.

## Evidence

| Evidence | What the PR records |
| --- | --- |
| Author self-review | The author identifies the scope, reads the full diff, checks the task's acceptance criteria against the tests, and lists remaining limits. Use the [self-review checklist](#author-self-review). |
| Independent review | A reviewer who did not author or implement this version inspects the exact head and reports their verdict and findings. A fresh-context Baker Street review qualifies for this evidence when it identifies the head, acceptance criteria, and evidence it inspected. |
| Bot status | Record approval, actionable findings, rate limit, timeout, or silence as observed. A rate-limit notice, a dismissed stale review, and a bot comment with no actionable findings each contribute zero independent review evidence. An automated approval is bot status. Process outstanding actionable findings even if the bot later becomes unavailable. |
| Owner approval | On a safety-critical PR, James or an explicitly designated human code owner who did not author the change records GitHub approval for the reviewed head. A qualified human reviewer can supply both independent review and owner approval if they record the substantive review and the approval. A decision that names James as its decider still needs his own decision. |

The required complete CI check is [`lint-and-test`](../../.github/workflows/ci.yml). Cite a successful pull-request CI run whose recorded head and base match the current pair and whose checkout tested their integration candidate. A skipped, neutral, cancelled, missing, or stale result supplies no passing evidence. Inspect other applicable workflow jobs and issue-specific receipts, including `rust-core` and the parity matrix when the issue calls for them. The fast tier supplies the [clean-head receipt](../../CONTRIBUTING.md#request-a-hosted-fast-tier-receipt) before marking a code-changing PR ready. The complete tier supplies the required CI check before merging.

## Safety-critical paths

The Bash baseline at `ad762cf` includes `lib/030-time-refs-records.sh` through `lib/060-the-transition-plan.sh` for store selection, time and identity, snapshots, validation, and publication. It includes `lib/080-families.sh`, `lib/090-claim-planning.sh`, `lib/100-batch.sh`, `lib/110-release.sh`, `lib/140-extend.sh`, `lib/150-sweep.sh`, `lib/160-with.sh`, `lib/170-semaphores.sh`, and `schema/git-locks.schema.json`.

The enforceable path set should cover all of `lib/`, the generated `bin/git-locks`, `crates/git-locks-core/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, and the schema. It should also cover workflows, `Makefile`, `scripts/hooks/`, this policy, and the `CODEOWNERS` file. A change elsewhere that affects reservation identity, state integrity, who acquires or loses a lease, release and rollback guarantees, or the tests that establish those guarantees still needs safety-critical review. The maintainer responsible for the merge decides whether that rule applies and cites the affected invariant in the PR. Ask a code owner to resolve any disagreement before merging.

## Freshness, findings, and integration

- Record the head's full commit SHA, the base SHA used for the review, and the exact CI or witness run. A change to executable behavior, dependencies, schema, safety requirements, test assertions, or CI inputs is material. A base update that changes any of that evidence is material too. Request fresh review of the current diff and rerun affected validation.
- For a spelling or formatting fix after review, ask the reviewer to reaffirm the current SHA after inspecting the delta. GitHub must show current owner approval wherever the change requires it. Copies of old approval do not carry forward.
- Fix each human or bot finding with a linked commit and a verifying check, or answer it in its thread with the reason and evidence. Resolve conversations only after that record exists. An open change request, outstanding required review request, or unresolved conversation blocks merge.
- The maintainer who will merge compares the head SHA, CI receipts, review SHA, approval SHA, and disposition of findings immediately before merging. Missing evidence blocks the merge even when GitHub reports the PR mergeable. If automation performs the merge, supply the checked head as its expected SHA so a new push aborts the merge. Use `Closes git-stunts/locks#N` for the issue the PR completes. Use GitHub's merge-commit option to preserve the reviewed head and evidence commits. Verify both the reviewed head and the resulting merge commit are reachable from `origin/main`, and confirm closure of the intended issue.

## Author self-review

Use these items in the PR description alongside the validation and review links.

- [ ] I followed the affected paths from input to outcome and reviewed the full diff, including generated files.
- [ ] The PR ties the issue's criteria to checks on the current head. The record names any limits and outstanding failures.
- [ ] The PR identifies its safety-critical paths and applicable additional review or decision, if any.
- [ ] Each finding links to its response, verifying change, or retained evidence.

## Branch protection

Observed on December 7, 2026, using the GitHub API. `lint-and-test` is the only required status check. The API returned `strict: false`; #92 and #141 describe an earlier `true` value. The proposal restores strict checking and makes the scoped human approval enforceable. [GitHub branch protection documentation](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-protected-branches/about-protected-branches)

| Setting | Observed | Proposed for #141 |
| --- | --- | --- |
| Required CI check | `lint-and-test` | `lint-and-test` |
| Require branches up to date with base | Off | On |
| Global approving review count | 0 | 0 |
| Dismiss stale approvals | On | On |
| Require latest push approval | Off | Off. Stale dismissal and explicit head binding apply. |
| Require approving code owner review | Off | On for the listed paths, with eligible human owners assigned in base-branch `CODEOWNERS`. |
| Require resolved conversations | On | On |
| Enforce protection for administrators | Off | On |
| Force pushes and deletion | Off | Off |
| Linear history | Off | Off, so a merge commit can preserve the reviewed head. |
| Rulesets | None | None |
| Default workflow permissions and token approval | Read and disabled | Read and disabled |

The project owner or a repository administrator he authorizes can apply these settings after James approves the exact change. Before applying, #141 must show that an ordinary documentation PR can still merge without a global approval and that a safety-critical PR cannot merge without an eligible human code owner. Verify explicit repository write access for the human code owners, including an alternate for owner-authored changes, before enabling enforcement. Keep the live settings if that prerequisite is unavailable.

GitHub settings enforce its check, approval, and conversation states. A push with an identical diff can leave a visible approval attached to an older head. In #141, require current-head review and approval references for safety-critical changes through the existing `lint-and-test` gate and show that a stale approval blocks it even when the diff is identical. Show that a skipped or neutral result for a required shard cannot yield a passing gate. The merge maintainer remains responsible for the semantic classification, the substance of the independent review, and issue-specific evidence. On acceptance, reconcile #141's acceptance criteria through Taskalisk as part of landing this decision. Record the settings in this table and the worked cases, including one semantically safety-critical change outside the listed paths. Retain #141's cancelled-check and rate-limit cases.

## Worked cases

| Case | Verdict | Evidence that changes the verdict |
| --- | --- | --- |
| A safety-critical PR still shows approval of `H1` after its head moved to `H2`. | Block. | Independent review and owner approval cite `H2`, and the complete check for the current candidate succeeds. |
| An approval lands, then the author pushes a fix to how a wrapper handles a failed renewal. | Block, even if the new check is green. | The reviewer checks the changed lifecycle and its tests. The owner approves the new head. |
| One shard is cancelled and a previous head passed. | Block. | The current candidate's complete check succeeds after every required shard succeeds. A cancellation never transfers the previous result. |
| An independent reviewer finds a path that can publish after losing authority. The author links a fix and a passing witness. | Block until the reviewer verifies the correction and the thread is resolved. | The resolved thread records the verified fix, the current head has its required approvals, and current CI succeeds. |

The earlier alternatives were the existing check-and-conversation policy and a solo checklist supplemented by bot status. Both avoid some waiting. Neither supplies an independent assessment of changes that decide ownership, publication or command lifetime.
