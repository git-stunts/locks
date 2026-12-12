# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: triage investigation, sole investigator.
Prior exposure: this pass ran in the front-office context after the head was sealed and the prior case was read for series continuity. Fresh contexts were unavailable. Watson and Moriarty were not commissioned.

## Reading and execution basis

Read at `b98b892b1de7531ae1de43d51fc2c7c297e93eb2`: `CHANGELOG.md`, `docs/usage.md`, `lib/140-extend.sh`, `lib/000-prelude.sh`, `lib/170-semaphores.sh`, `bin/git-locks`, `crates/git-locks-core/src/lifecycle.rs`, `crates/git-locks-core/src/semaphore.rs`, `crates/git-locks-core/src/bin/git-locks-preview/lifecycle.rs`, `test/renewal.py`, `test/output-contract.py`, `schema/git-locks.schema.json`, `CONTRIBUTING.md`, issue #392, the pull request body, and the prior round-4 case.

Delta basis: `DELTA_ANCESTOR` from `daaf0895699cca03a1f4ee42bb5d22cdd8529768` to the sealed head. `git merge-base --is-ancestor` holds. The parent of the sealed head is the prior reviewed head. `git diff --name-status` reports only `CHANGELOG.md`. The hunk replaces one Unreleased line.

Implementation identity against the prior head: `lib/140-extend.sh`, `lib/000-prelude.sh`, `lib/050-the-snapshot.sh`, `bin/git-locks`, `crates/git-locks-core/src/lifecycle.rs`, `crates/git-locks-core/src/semaphore.rs`, `crates/git-locks-core/src/bin/git-locks-preview/lifecycle.rs`, `docs/usage.md`, `test/renewal.py`, `test/output-contract.py`, and `schema/git-locks.schema.json` have the same blob IDs at both heads.

Not executed in this case: renewal suites, output-contract suite, Bash CLI probes, and the Rust preview binary. Prior round-4 execution at `daaf0895699cca03a1f4ee42bb5d22cdd8529768` is REPORTED. Triage uses source inspection.

## Claims

H-C-1: The delta from the prior READY head changes only the Unreleased changelog entry for #392.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: `git diff daaf0895699cca03a1f4ee42bb5d22cdd8529768..b98b892b1de7531ae1de43d51fc2c7c297e93eb2` names `CHANGELOG.md` only, one insertion and one deletion. The new line is `Guarded \`extend\` (Bash and the Rust preview) renews weighted semaphore slots together with the job and its paths, preserving slot counts and reporting the renewed semaphores (#392).`

H-C-2: The revised entry names the implementations that perform guarded slot renewal.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: Bash `cmd_extend` calls `plan_guarded_slot_renewal` when `--acquisition` is present. That planner matches `slots/${job}`, keeps the rewritten blob's other fields, and emits `semaphores` when names were renewed. Rust `plan_extend` walks slot records for the job when an acquisition guard is present, rewrites slot expiry through `rewrite_slot_expiry`, which keeps `count`, and returns sorted semaphore names. The preview writer emits `semaphores` when that list is nonempty. The previous wording named only Bash.

H-C-3: Guarded extend renews matching live slots with the job and paths, keeping count and acquisition and moving generation.
Assessment: SUPPORTED as source correspondence at this head. Basis: SOURCE. Runtime was not re-executed here. Prior execution at the identical implementation blobs is REPORTED.
Evidence: Bash rewrite replaces `expires:` lines from the snapshot blob and leaves other lines, including `count`. Rust `rewrite_slot_expiry` copies `count` and acquisition. Both planners advance the semaphore generation. `test/renewal.py` `weighted_slots` asserts counts 2 and 1, shared expiry and acquisition, and a changed generation.

H-C-4: If any matching slot is superseded or expired, the whole renewal is refused and nothing is written.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Prior execution is REPORTED.
Evidence: Bash refuses `superseded` on acquisition mismatch and `expired` when stored expiry is not greater than the observation time, and exits before `transact`. Rust returns `Superseded` or `Expired` with an empty plan. `test/renewal.py` refusal cases compare the authoritative root.

H-C-5: The extended reply names renewed semaphores. A job without slots keeps the previous reply shape.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Prior execution is REPORTED.
Evidence: Bash emits `semaphores` only when at least one slot was renewed. The preview omits the field when the name list is empty. `extend_reports_renewed_semaphores` asserts `['pool']`. The schema declares optional `semaphores`.

H-C-6: Prior repaired findings remain repaired at this head.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: the implementation, tests, schema, and assembled executable are unchanged from the prior READY head, where those repairs were checked.

H-C-7: Follow-up findings F-1 through F-4 remain open and unchanged in mechanism.
Assessment: SUPPORTED. Basis: SOURCE.
Evidence: help text, `sem acquire` acquisition minting, slot matching by job name, and the pull request body are unchanged from the prior head. Details are in the prior-finding table.

## Prior findings checked anew

| Prior finding | State at this head |
| --- | --- |
| F-1 help omits slot renewal | Still CONFIRMED FOLLOW_UP. `lib/000-prelude.sh` still says extend moves a live lock's expiry to now plus TTL, keeping its paths and family. |
| F-2 separately acquired slot refuses superseded | Still CONFIRMED FOLLOW_UP. `sem acquire` mints an acquisition when none is kept. Guarded renewal matches slot acquisition to the job acquisition. |
| F-3 leftover slot for a reused job name | Still CONFIRMED FOLLOW_UP. Matching remains `slots/${job}` / `slot.job() != job`. |
| F-4 body cites earlier heads | Still CONFIRMED FOLLOW_UP. The body still cites `79c288e` and `4c65bc1`. |
| Last-field expiry rewrite left the old expiry | Remains repaired in unchanged Bash rewrite source. |
| Rust planner lacked the shared slot semantics | Remains repaired in unchanged `plan_extend`. Preview execution was not repeated here. |
| Single-semaphore fixture | Remains repaired. Fixture still uses `cpu` and `cpu-b`. |
| Output-contract fixture omitted `semaphores` | Remains repaired. Fixture still present. |
| Failed second slot read could publish an unreadable record | Remains repaired. Rewrite still uses snapshot `BLOB`. |
| Bash and Rust name order could differ | Remains repaired. Bash still sorts with `LC_ALL=C`; Rust still sorts names. |
| Zero-padded stored expiry could survive rewrite | Remains repaired. Any `expires: ` line is still replaced. |
| Unchecked slot enumeration could acknowledge a partial renewal | Remains repaired. `refs_under` failure still calls `fail`. |
| Refusal order could vary | Remains repaired to sorted enumeration in unchanged source. |

## Findings

H-F-1: Command help for `extend` does not mention semaphore-slot renewal or slot refusal. Confirmed by source. The usage command table states the slot rule for the Bash reference.

H-F-2: A slot created by `sem acquire` for a claimed job carries its own acquisition, so guarded extend refuses `superseded` and writes nothing. Confirmed by source correspondence with the prior executed observation.

H-F-3: A leftover slot for a reused job name refuses guarded renewal of the replacement acquisition and writes nothing. Confirmed by source correspondence with the prior executed observation.

H-F-4: The pull request body cites verification for earlier heads `79c288e` and `4c65bc1`. Confirmed by source.

No new finding is required for the changelog wording. The revised entry matches the guarded renewal implemented in Bash and the Rust preview.

The usage table still attributes the slot rule to the Bash reference. That sentence is accurate for the production CLI. It is unchanged by this delta and does not contradict the changelog.

## Coverage limits

Watson, Moriarty, recall, and probe triage were not performed; this is triage. Suites and CLI probes were not re-executed. The Rust preview was not executed. Enumeration failure was not injected. Sequential review was not blind. Complete CI is outside this verdict.

Stateful rows for retry, saved evidence, identity, and CLI wiring are unchanged from the prior head and were not re-exercised in this case. The changelog hunk has no runtime behavior.

## Next checks

None required for this scoped decision. Optional follow-up remains the help text, the separately acquired and leftover slot cases, and the pull request body citation.
