# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: initial verification, labeled sequential pass.
Prior exposure: this pass followed Watson's first deposition in the same reviewer context. Watson's findings were not used as evidence. The sealed head, issue #392, the delta from 4c65bc1, and the renewal sources were inspected. Fresh contexts were unavailable.

## Reading and execution basis

Read at `daaf0895699cca03a1f4ee42bb5d22cdd8529768`: `lib/140-extend.sh`, `lib/050-the-snapshot.sh`, `lib/055-record-validation.sh`, `lib/057-state-invariants.sh`, `lib/060-the-transition-plan.sh`, `lib/160-with.sh`, `lib/170-semaphores.sh`, `lib/000-prelude.sh`, `bin/git-locks`, `crates/git-locks-core/src/lifecycle.rs`, `crates/git-locks-core/src/semaphore.rs`, `crates/git-locks-core/src/bin/git-locks-preview/lifecycle.rs`, `crates/git-locks-core/tests/claim.rs`, `test/renewal.py`, `test/output-contract.py`, `schema/git-locks.schema.json`, `docs/usage.md`, `CHANGELOG.md`, issue #392, and the pull request body.

Delta basis: `DELTA_ANCESTOR` from `4c65bc1ddb71132bcffe782f03349b9139ec6ab7` to the sealed head. Feature files changed since that head include the expiry rewrite, snapshot enumeration check, name sort, renewal fixture, and later merges of main. `lib/140-extend.sh` is unchanged between first parent `716be426a98ade72f1f4c7af699fa85f0afb8c2f` and the merge commit. `scripts/build.sh` output matched committed `bin/git-locks` (SHA-256 `720d1eb19b2c4f08946903320a54351b390628f9969b6fca96530636b41e1024`).

Executed in the guarded Docker worker from the sealed worktree:

- `python3 scripts/docker-run.py python3 test/renewal.py` — 12 cases passed, 0 failed.
- `python3 scripts/docker-run.py python3 test/output-contract.py` — 73 fixtures passed, 0 failed, including `extend-reports-renewed-semaphores`.
- `python3 scripts/docker-run.py python3 probe_renewal.py` — custom probes recorded under Moriarty evidence; Holmes uses those observations as executed evidence of the same candidate.

Not executed: the Rust preview binary. The tests image used here does not provide Cargo. Prior comments that the shared renewal suite passed against the Rust preview at `4c65bc1` are REPORTED only. Complete CI and the fast-tier receipt are outside this verdict.

## Claims

H-C-1: Guarded extend renews every live slot for the job that carries the job acquisition, in the same plan as the job record and path refs, keeping count and acquisition and moving the semaphore generation.
Assessment: SUPPORTED for the Bash CLI. Basis: SOURCE, EXECUTED.
Evidence: `plan_guarded_slot_renewal` matches `slots/${job}`, checks acquisition and expiry, rewrites `expires:` from the snapshot blob, plans the slot write and `sem_plan_generation`, then `cmd_extend` publishes through `transact`. The weighted renewal case kept counts 2 and 1, aligned expiry 135, preserved acquisition, and changed both generations. Probe `path-index-and-repeat` showed the path entry and `jobs/j` sharing the renewed record, and a second renewal advanced generation again. Probe `ttl-shorten` set both expiries to 108 and kept count 2.

H-C-2: If any matching slot is superseded or expired, the whole renewal is refused and the root is unchanged.
Assessment: SUPPORTED for the Bash CLI. Basis: SOURCE, EXECUTED.
Evidence: acquisition mismatch calls `renewal_refusal` with `superseded`; expiry not greater than the observation time calls it with `expired`. Refusal exits before `transact`. Suite cases for superseded, expired, and wrong-guard left the root unchanged. Probe `expiry-equality` refused `expired` when the slot expiry equalled the clock, and left the job expiry at 120. Probe `wrong-guard` refused `superseded` and left slots unchanged.

H-C-3: The extended reply names renewed semaphores. A job without slots keeps the previous reply shape.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: names are sorted with `LC_ALL=C` and emitted only when at least one slot was renewed. The suite expected `["cpu", "cpu-b"]`. Probe `no-slot-guarded` printed `{"event":"extended","job":"j","expires":135}` with keys event, expires, and job. Output-contract fixture `extend-reports-renewed-semaphores` passed and asserted `semaphores == ['pool']`.

H-C-4: After `with --sem` and guarded extend, `show --job` and `sem show` report the same new expiry and acquisition.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: `test/renewal.py` `weighted_slots` asserted equal expiry and acquisition for `cpu` and `cpu-b`.

H-C-5: Extend with a different acquisition changes neither the job record nor its slots.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: suite `refuse weighted renewal: wrong-guard` and probe `wrong-guard`.

H-C-6: When one slot alone has been superseded, extend refuses and leaves the job record unchanged.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: suite `refuse weighted renewal: superseded` releases and reacquires `cpu-b`, then asserts refusal and an unchanged root.

H-C-7: Wrapper cleanup still releases the job and its slots after a renewal.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: after `weighted_slots`, both semaphore slot lists were empty and `show --job j` failed. Cleanup matches still-owned slots by acquisition, which renewal preserves.

H-C-8: Jobs without semaphore slots keep prior extend behaviour.
Assessment: SUPPORTED. Basis: EXECUTED.
Evidence: the original renewal cases for expiry, guard, invalid guard, and retry still passed. Probe `no-slot-guarded` succeeded with the previous reply keys.

H-C-9: The merge of origin/main including #512 leaves guarded renewal intact in the committed executable.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: `lib/140-extend.sh` matches the first parent. The assembled script matches `bin/git-locks`. The renewal suite and output-contract suite passed against that executable after the merge.

H-C-10: The Rust preview planner applies the same slot guard, rewrite, generation move, and sorted names.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime of the preview was not executed in this case.
Evidence: `plan_extend` walks slot entries for the job when an acquisition guard is present, refuses superseded or expired slots, rewrites slot expiry, advances generation, and sorts names. The preview reply emits `semaphores` when the list is nonempty. `lifecycle.rs` did not change between 4c65bc1 and the sealed head.

H-C-11: Prior findings remain repaired at this head.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED.
Evidence: expiry rewrite replaces every `expires: ` line from the snapshot blob, including a last-field and zero-padded value; the suite reorders expiry last and pads it, and passed. The second `cat-file` read is gone. Names are sorted. `refs_under` failure stops publication. Enumeration order is the sorted ref order, and refusal probes returned a stable reason for each arrangement. The output-contract fixture for `semaphores` exists and passed. The renewal fixture uses two semaphores.

## Prior findings checked anew

| Prior finding | State at this head |
| --- | --- |
| Last-field expiry rewrite left the old expiry | Repaired. Rewrite walks lines and replaces `expires: `. Suite covers reordered last expiry. |
| Rust planner lacked the shared slot semantics | Repaired in source. Preview execution was not repeated here. |
| Single-semaphore fixture | Repaired. Fixture uses `cpu` and `cpu-b`. |
| Output-contract fixture omitted `semaphores` | Repaired. Fixture passed. |
| Failed second slot read could publish an unreadable record | Repaired. Rewrite uses `BLOB` from the validated snapshot. |
| Bash and Rust name order could differ | Repaired. Bash sorts with `LC_ALL=C`; the suite expects `cpu` then `cpu-b`. |
| Zero-padded stored expiry could survive rewrite | Repaired. Any `expires: ` line is replaced. Suite pads the stored value. |
| Unchecked slot enumeration could acknowledge a partial renewal | Repaired. `refs_under` failure calls `fail`. |
| Refusal order could vary | Repaired to sorted enumeration. Probes observed deterministic reasons. |

## Findings

H-F-1: Command help for `extend` does not mention semaphore slots. Confirmed by source and by executed `help` output. The usage command table states the slot rule.

H-F-2: A slot created by `sem acquire` for a claimed job carries a different acquisition. Guarded extend then refuses `superseded` and leaves the root unchanged. This matches the rule that a slot with another acquisition refuses the renewal.

H-F-3: After a job is released, a leftover slot for that job name remains. A later claim of the same name cannot be renewed with `--acquisition` while that slot record remains; the observed refusal is `superseded`, and the root is unchanged. Unguarded extend of the replacement succeeded.

## Coverage limits

Rust preview execution was not performed. Enumeration failure was inspected in source and was not injected. Complete CI was not part of this examination. The delta did not re-examine unrelated main history beyond the contracts the merge touches for this executable.
