# Current findings

Decision: READY for head `daaf0895699cca03a1f4ee42bb5d22cdd8529768`.

This examination covers guarded `extend --acquisition` renewal of a job's semaphore slots under the same acquisition guard, after the merge of `origin/main` that includes #512. It reassesses the head after the earlier READY at `4c65bc1`, which is stale for this head. It is the Baker Street verdict only.

No finding requires a repair before this scoped decision. Follow-up findings F-1 through F-4 remain open below HIGH severity and do not prevent READY.

## Required repairs

None.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-1 | LOW | CONFIRMED | FOLLOW_UP | Command help for `extend` does not mention semaphore-slot renewal or slot refusal. |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | A slot created by `sem acquire` for a claimed job has its own acquisition, so guarded extend refuses `superseded` and writes nothing. |
| F-3 | LOW | CONFIRMED | FOLLOW_UP | A leftover slot for a reused job name refuses guarded renewal of the replacement acquisition and writes nothing. |
| F-4 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull request body cites verification for earlier heads. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-1: Executed `git locks help` still says extend moves a live lock's expiry to now plus TTL, keeping its paths and family. The usage command table states that guarded renewal updates paths and slots together, and that a superseded or expired slot refuses the whole renewal.

F-2: Probe `separate-sem-acquire` created a slot whose acquisition differed from the job. Guarded extend refused `superseded`, left the root unchanged, and left the job expiry at 120. Issue #392 requires refusal when a slot is superseded.

F-3: After a job release, the slot record remained. A later claim of the same name was refused `superseded` by guarded extend, and the root stayed unchanged. Unguarded extend of the replacement succeeded. The acceptance cases renew the same `with` acquisition.

F-4: The body cites `79c288e` and `4c65bc1`. This examination covers `daaf0895699cca03a1f4ee42bb5d22cdd8529768` directly.

Earlier findings from previous heads were checked anew. The last-field expiry rewrite, Rust slot planning, two-semaphore fixture, output-contract `semaphores` fixture, snapshot rewrite, name sort, zero-padded expiry, enumeration failure check, and deterministic refusal order remain repaired at this head.

## Checks that passed

Guarded renewal of weighted slots kept count and acquisition, aligned expiry, moved generation, and named `cpu` and `cpu-b`. Wrapper cleanup released the job and slots afterwards.

A superseded slot, an expired slot, a wrong acquisition, and a slot whose expiry equalled the clock refused the renewal and left the root unchanged.

A path-only guarded extend omitted `semaphores`. Another job's slot stayed unchanged. A shorter TTL moved the slot expiry with the job.

`test/renewal.py` passed 12 cases. `test/output-contract.py` passed 73 fixtures, including `extend-reports-renewed-semaphores`. The assembled executable matched committed `bin/git-locks`.

## Checks that failed or remained unexamined

No examined acceptance check failed.

The Rust preview was not executed in this case. Enumeration failure was inspected in source and was not injected. Sequential investigator passes were not blind. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed because a fresh context was unavailable.

## Evidence

- Holmes testimony: `round-4/holmes.md` on the evidence branch
- Watson first deposition: `round-4/watson-first.md`
- Watson recall: `round-4/watson-repairs.md`
- Moriarty testimony: `round-4/moriarty.md`
- Decision check: `round-4/checker.md`
- Blind pass record: `round-4/blind_pass.md`
- Case file: `round-4/case.md`

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
