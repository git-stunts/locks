# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the same reviewer sealed the head, performed the triage Holmes pass, and prepared the draft case. The reviewer did not author the pull request.
Fresh checker context: unavailable.
Manner: plain.

Draft decision: CHANGES_REQUIRED for head `86fd04f446354b5bf7619bdf4c754b66b6dbb274`.

## Decision obligations

C-1 Bash budget coverage: HOLDS as source correspondence. `with_verify` and `with_cleanup` call `GIT_ADMISSION_BUDGET=1 snapshot`. `g` then uses `admission_git_within_budget`. Batch input and hash names are staged before Git starts. Runtime was not executed.

C-2 verification timeout mapping: HOLDS as source correspondence. Snapshot read failure exits through `store_error` as `store-read`. The wrapper emits `with-failed` reason `verification` for a status other than 1 and returns 125. Launch occurs only after verification returns 0.

C-3 cleanup timeout mapping: HOLDS as source correspondence. Cleanup snapshot failure is captured by `cmd_with`, which emits `with-failed` reason `cleanup` when the status is neither 0 nor 125, and sets status 125.

C-4 Bash inherited descriptors: HOLDS as source correspondence. Budgeted reads capture output on a regular file. Batch and hash inputs are fully written before Git starts.

C-5 Rust budgeted source: HOLDS as source correspondence. Admission, reverification, renewal, and release use the traced budgeted store.

C-6 Rust output cancellation: HOLDS as source correspondence. Output workers wait in `pipe_ready`. Dropping `cancel_writer` wakes a worker blocked in `poll`.

C-7 Rust stdin cancellation: HOLDS as a refutation of the return guarantee. `write_pipe` calls blocking `stdin.write` of up to 512 bytes after `POLLOUT`. Linux documents that such a write can block when fewer bytes are free than requested. Cancellation does not interrupt that write. The deadline path joins the writer before returning `Bounded::Deadline`.

C-8 merge integration: HOLDS. The merge-tree result matches the sealed head tree. Budgeted snapshot calls remain. Main-side `refs_under` behavior remains. The assembled executable matches the committed file.

C-9 assembled executable: HOLDS. Assembly into the case store matched `bin/git-locks`.

## Material reassurances

The claim that Bash applies the budget to verification and cleanup reads holds for the inspected call sites and assembled executable.

The claim that Rust output cancellation returns when an external writer remains holds for workers blocked in `poll`.

The claim that bounded Rust I/O returns at the deadline does not hold for a stdin write that has blocked and a reader that remains open.

## Required repairs

F-1 REQUIRED_REPAIR: HOLDS. The finding is CONFIRMED. The impact chain names a violation of the 10-second Git budget on verification and cleanup, and loss of the timeout return that those paths need in order to report failure and, after verification, attempt cleanup. That meets the adverse-consequence rule.

R-1 is proposed, not implemented. Its wording asks for nonblocking or otherwise cancellable stdin writes and a regression with a retained reader. That addresses the blocked write and the join. It does not claim the repair is already present.

## Probe dispositions

P-1 ARCHIVE: HOLDS. Triage executed no probe. The proposed later regression remains unvalidated and is not required to establish the source defect.

## Coverage

Polling and retry behavior was inspected in source and not executed. That NOT_EXERCISED row is a coverage limit and stays visible. The decision does not depend on a runtime reproduction, because source and documented pipe rules establish the blocked write and the uncancelled join.

Saved positive evidence is INAPPLICABLE. Identity and readiness checks were inspected in source. CLI recovery commands are INAPPLICABLE beyond the inspected error mapping. Repository conventions were inspected; host lint and suites were not run.

Coverage limits that remain visible: Watson, Moriarty, recall, and probe triage were not performed; suites and the Rust preview were not executed; sequential review was not blind; a fresh checker context was unavailable; the fresh blind code pass was not performed.

## Decision

CHANGES_REQUIRED holds. F-1 is an open HIGH finding and a required repair. F-2 and F-3 are follow-ups below HIGH severity. The path to READY is repair of F-1.

This is not BLOCKED: the defect is a required repair of the timeout guarantee, and ordinary verification and cleanup can still complete when Git reads proceed. It is not INVESTIGATION_REQUIRED: the mechanism is established by source.

Recommendation: issue as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
