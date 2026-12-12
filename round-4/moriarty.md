# Moriarty testimony

Role: Moriarty.
Manner: plain.
Phase: falsification, labeled sequential pass.
Prior exposure: this pass followed the earlier sequential inspection in the same reviewer context. Sibling conclusions were not treated as evidence. Fresh contexts were unavailable.

## Execution and isolation

Probes ran through `python3 scripts/docker-run.py` from the sealed review worktree. The runner copies tracked and untracked files into the `git-locks-tests` worker, uses network mode `none`, mounts no host checkout, and runs as the image user. Image `git-locks-tests:local` id `sha256:a37d660833763d2c8fec39bb187a804a3fd04e4ac947059f1f130b4c33fee69a`. Docker server 29.8.2.

Commands:

- `python3 scripts/docker-run.py python3 test/renewal.py`
- `python3 scripts/docker-run.py python3 test/output-contract.py`
- `python3 scripts/docker-run.py python3 probe_renewal.py`

The probe script is `evidence/moriarty/probe_renewal.py`. Output is `evidence/moriarty/probe-renewal.log`. Working directory inside the worker is the copied source root. Clock control used `GIT_LOCKS_TEST_HOOKS=1` and `GIT_LOCKS_NOW`.

## Attempts

M-A-1: A job without slots keeps the old reply.
Hypothesis: guarded extend of a path-only job omits `semaphores`.
Oracle: exit 0 and keys event, expires, job.
Outcome: NOT_REPRODUCED as a defect. Probe `no-slot-guarded` printed `{"event":"extended","job":"j","expires":135}`.
Limit: one path-only claim.

M-A-2: Unguarded extend renews slots.
Hypothesis: extend without `--acquisition` also moves slot expiry.
Oracle: slot expiry after unguarded extend.
Outcome: NOT_REPRODUCED. Job expiry moved from 120 to 135; slot expiry stayed 120. The documented slot update is the guarded form.
Limit: one wrapper fixture.

M-A-3: Renewal changes another job's slot.
Hypothesis: guarded extend of `j` rewrites `k`'s slot.
Oracle: `gpu` slot record and expiry for job `k`.
Outcome: NOT_REPRODUCED. `k`'s slot record and expiry 120 stayed the same; `j`'s `cpu` slot moved to 135.
Limit: one concurrent pair.

M-A-4: A shorter TTL leaves the slot at the old expiry.
Hypothesis: shortening renewal updates the job and leaves the slot.
Oracle: both expiries equal 105 + 3.
Outcome: NOT_REPRODUCED. Both became 108. Count stayed 2. Generation changed.
Limit: one weighted slot.

M-A-5: A slot whose expiry equals the clock is still renewed.
Hypothesis: equality is treated as live.
Oracle: refusal `expired` and unchanged root.
Outcome: NOT_REPRODUCED. Clock 101 equalled slot expiry 101; extend refused `expired`; root unchanged; job expiry stayed 120.
Limit: one refreshed slot.

M-A-6: Combined slot failures produce an unstable refusal.
Hypothesis: one expired slot and one superseded slot refuse without writing, and the reason follows enumeration order.
Oracle: exit 1, unchanged root, reason determined by sorted ref order.
Outcome: NOT_REPRODUCED as instability. Expired `cpu` with superseded `cpu-b` refused `superseded`. Expired `cpu-b` with superseded `cpu` refused `expired`. Both left the root unchanged. `cpu-b` sorts before `cpu` because `-` precedes `/`.
Limit: two arrangements of two names.

M-A-7: A separately acquired slot is renewed under the job guard.
Hypothesis: `sem acquire` creates a slot the guarded extend will renew with the job.
Oracle: slot acquisition versus job acquisition, and the extend result.
Outcome: CONFIRMED_FINDING as observed behavior, not as a contract breach. The acquisitions differed. Guarded extend refused `superseded`, left the root unchanged, and left the job expiry at 120. Unguarded extend then moved the job expiry to 135 and left the slot at 120.
Finding: M-F-2.
Limit: one separately acquired slot.

M-A-8: A leftover expired slot blocks guarded renewal after the job name is reused.
Hypothesis: release leaves the slot; a new claim of the same name cannot be guarded-renewed while that slot remains.
Oracle: refusal and unchanged root for the replacement acquisition.
Outcome: CONFIRMED_FINDING as observed behavior. After release, the expired slot record remained. Guarded extend of the replacement refused `superseded` and left the root unchanged. Unguarded extend of the replacement succeeded and set expiry 132.
Finding: M-F-3.
Limit: one leftover expired slot from `sem acquire`.

M-A-9: A leftover live slot blocks guarded renewal after reuse.
Hypothesis: a live slot left by the previous job lifetime refuses the replacement's guarded extend.
Oracle: refusal `superseded` and unchanged root.
Outcome: CONFIRMED_FINDING as the same mechanism as M-A-8. Guarded extend refused `superseded`; the leftover live slot remained.
Finding: M-F-3.
Limit: one leftover live slot.

M-A-10: Path index and repeated renewal.
Hypothesis: renewal leaves the path entry pointing at the old record, or a second renewal fails to advance generation.
Oracle: path blob id equals the job record; second renewal succeeds and generation changes.
Outcome: NOT_REPRODUCED. After the first renewal, `jobs/j` and the path entry shared record `5b934d88a6a936517b9b381fa5d346adac1c963d`. The second renewal succeeded, kept acquisition, and advanced generation. Reply names were `cpu`, `cpu-b`. Slot blobs kept count and acquisition.
Limit: one two-semaphore wrapper.

M-A-11: Slots-only wrapper renewal.
Hypothesis: `with --sem` without a path creates a job record that guarded extend renews.
Oracle: `show --job j` after admission.
Outcome: INCONCLUSIVE for renewal. `show --job j` returned missing, so no job record existed to extend. This is outside the path-and-slot acceptance cases.
Limit: one slots-only admission.

M-A-12: A wrong acquisition changes slots.
Hypothesis: a mismatched guard still rewrites slots.
Oracle: unchanged root and unchanged slot record.
Outcome: NOT_REPRODUCED. Refusal `superseded`; root and slot record unchanged.
Limit: one mismatch.

M-A-13: Help text describes slot renewal.
Hypothesis: `git locks help` names slot renewal for extend.
Oracle: help text.
Outcome: CONFIRMED_FINDING. Help says extend moves a live lock's expiry to now plus TTL, keeping its paths and family. It does not mention slots. `extend --help` prints only the synopsis.
Finding: M-F-1.
Limit: help output at this head.

M-A-14: Maintained renewal and output-contract suites.
Hypothesis: the acceptance fixtures fail at the sealed head.
Oracle: suite exit status.
Outcome: NOT_REPRODUCED. Renewal reported 12 cases passed. Output contract reported 73 fixtures passed, including the renewed-semaphores fixture.
Limit: the suites' own cases.

## Findings

M-F-1: Help omits slot renewal. Status CONFIRMED. Basis SOURCE, EXECUTED. Severity LOW. The usage table states the behavior.

M-F-2: Guarded extend refuses when a slot for the job was created by `sem acquire`, because that slot has its own acquisition. Status CONFIRMED. Basis EXECUTED. The refusal writes nothing. The issue requires refusal when a slot is superseded.

M-F-3: A leftover slot for a reused job name refuses guarded renewal of the replacement acquisition. Status CONFIRMED. Basis EXECUTED. The refusal writes nothing. Matching is by job name.

## Stateful coverage

Polling or retry: the renewal suite's retry cases recheck expiry and replacement after a paused publication. EXERCISED.
Saved positive evidence: a previously live slot is refused when it is expired at the observation clock, including equality. EXERCISED.
Identity: wrong guard, superseded slot, and matching acquisition were exercised. EXERCISED.
CLI wiring: extend arguments reach the guarded planner and the JSON reply. EXERCISED.
Repository conventions: renewal and output-contract suites ran in the guarded worker. Host lint was not run.

## Limits

Rust preview was not executed. Enumeration failure was not injected. Wrapper kill without cleanup was not used to create leftovers; release of the job left the slot, which is sufficient to observe the leftover record. Negative results apply only to the stated method and conditions.
