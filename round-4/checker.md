# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the same reviewer performed the sequential Watson, Holmes, and Moriarty passes, the recall, and this check. The reviewer did not author the pull request.
Fresh checker context: unavailable.
Manner: plain.

Draft decision: READY for head `daaf0895699cca03a1f4ee42bb5d22cdd8529768`.

## Decision obligations

C-1 guarded slot renewal: HOLDS. `plan_guarded_slot_renewal` rewrites matching live slots in the same plan as the job and paths. The weighted suite kept counts and acquisition, aligned expiry, and changed generation. Probe `path-index-and-repeat` showed the path entry sharing the renewed job record.

C-2 refusal writes nothing: HOLDS. Suite refusal cases and probes for wrong guard, expiry equality, superseded slot, and combined failures left the root unchanged.

C-3 reply shape: HOLDS. Renewed names were sorted. A path-only guarded extend omitted `semaphores`. The output-contract fixture for renewed semaphores passed.

C-4 shared expiry and acquisition: HOLDS. The weighted renewal case compared `show --job` and `sem show`.

C-5 different acquisition: HOLDS. Wrong-guard refusal left job expiry and slot records unchanged.

C-6 one superseded slot: HOLDS. The maintained superseded case refused and left the root unchanged.

C-7 cleanup after renewal: HOLDS. After the weighted case, slots were released and the job was gone.

C-8 jobs without slots: HOLDS. The original renewal cases passed, and the path-only reply kept the previous keys.

C-9 merge preservation: HOLDS. `lib/140-extend.sh` matches the first parent. The assembled script matches `bin/git-locks`. The suites passed against that executable.

Prior findings: HOLDS as repaired at this head, on the evidence recorded in the Holmes testimony.

## Material reassurances

The claim that refusal preserves the original root holds for the executed refusal cases.

The claim that a job without slots keeps the previous reply shape holds for the executed path-only renewal.

The claim that cleanup still releases after renewal holds for the weighted wrapper case.

## Required repairs

None. F-1 through F-4 are FOLLOW_UP and below HIGH severity. Their consequences do not meet the adverse-consequence rule for REQUIRED_REPAIR: the usage table states the slot rule, the differing-acquisition and leftover-slot refusals match the specified superseded-slot rule and write nothing, and the pull request body citation does not change the sealed behavior.

## Probe dispositions

P-1 ARCHIVE: HOLDS. Custom probes are investigative evidence. The maintained suites express the acceptance contract and passed.

P-2 ARCHIVE: HOLDS. Equality and shortening probes are optional later cases and are not required for this decision.

## Coverage

Stateful rows for retry, saved evidence, identity, CLI wiring, and repository conventions are marked EXERCISED for the Bash CLI.

Coverage limits that remain visible: fresh blind code pass not performed; Rust preview not executed; enumeration failure not injected; sequential passes were not blind.

These limits do not leave a material Bash invariant unverified by inspection alone. The acceptance behavior was executed against the committed executable.

## Decision

READY holds for the examined scope. No open CRITICAL or HIGH finding remains. Follow-ups F-1 through F-4 do not prevent READY. The path to READY is empty because no required repair remains.

Round 4 is authorized by the explicit request to reassess the new head. The prior READY claimed zero open findings.

Recommendation: issue as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
