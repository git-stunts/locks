# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the same reviewer sealed the head, performed the triage Holmes pass, and prepared the draft case. The reviewer did not author the pull request. Prior findings from round 1 were visible.
Fresh checker context: unavailable.
Manner: plain.

Draft decision: CHANGES_REQUIRED for head `9f61148729a9e44787de4711cbd2270f1c01ea6c`.

Claims about the sealed head use committed blobs. Uncommitted edits that appeared during examination were excluded from HEAD claims.

## Decision obligations

C-1 Bash budget coverage: HOLDS as source correspondence. `with_verify` and `with_cleanup` call `GIT_ADMISSION_BUDGET=1 snapshot`. The delta does not change those files. Runtime was not executed.

C-2 verification timeout mapping: HOLDS as source correspondence. Snapshot read failure exits through `store_error` as `store-read`. The wrapper emits `with-failed` reason `verification` for a status other than 1 and returns 125. Launch occurs only after verification returns 0.

C-3 cleanup timeout mapping: HOLDS as source correspondence. Cleanup snapshot failure is captured by `cmd_with`, which emits `with-failed` reason `cleanup` when the status is neither 0 nor 125, and sets status 125.

C-4 Bash inherited descriptors: HOLDS as source correspondence. Budgeted reads capture output on a regular file. Batch and hash inputs are fully written before Git starts.

C-5 Rust budgeted source: HOLDS as source correspondence. Admission, reverification, renewal, and release use the traced budgeted store.

C-6 Rust output cancellation: HOLDS as source correspondence. Output workers wait in `pipe_ready`. Dropping `cancel_writer` wakes a worker blocked in `poll`.

C-7 Rust stdin cancellation: HOLDS as a refutation of the return guarantee. Committed `write_pipe` calls blocking `stdin.write` of up to 512 bytes after `POLLOUT`. The committed source does not set the child stdin pipe nonblocking. Linux documents that such a write can block when fewer bytes are free than requested. Cancellation does not interrupt that write. The deadline path joins the writer before returning `Bounded::Deadline`.

C-8 merge integration: HOLDS. The merge-tree result matches the sealed head tree. Budgeted snapshot calls remain.

C-9 assembled executable: HOLDS. Assembly into the case store matched `bin/git-locks`.

C-10 cancellation-pipe Spawn mapping: HOLDS. Committed `run_bounded` maps `io::pipe()` failure to `Bounded::Spawn` before `command.spawn()`. That matches `capture_output` and the `Bounded::Spawn` contract that Git could not be started and did nothing.

C-11 publication classification: HOLDS. `publish` maps `Bounded::Spawn` to `Publication::Failed` and `Bounded::Io` to `Publication::Uncertain`. A pipe failure before spawn means the transaction did not start.

C-12 post-start failures: HOLDS. Later I/O failures remain `Bounded::Io`. A deadline kill remains `Bounded::Deadline`.

C-13 F-1 repaired: HOLDS as a refutation. Committed `write_pipe` is unchanged from the prior head except for surrounding line context. The delta changes only the cancellation-pipe error mapping.

## Material reassurances

The claim that Bash applies the budget to verification and cleanup reads holds for the inspected call sites and assembled executable.

The claim that Rust output cancellation returns when an external writer remains holds for workers blocked in `poll`.

The claim that bounded Rust I/O returns at the deadline does not hold for a stdin write that has blocked and a reader that remains open.

The claim that a pre-spawn cancellation-pipe failure is a known startup failure holds for the publication and migration mappings.

## Required repairs

F-1 REQUIRED_REPAIR: HOLDS. The finding is CONFIRMED at the sealed head. The impact chain names a violation of the 10-second Git budget on verification and cleanup, and loss of the timeout return that those paths need in order to report failure and, after verification, attempt cleanup. That meets the adverse-consequence rule.

R-1 remains unimplemented at the sealed head. Its wording asks for nonblocking or otherwise cancellable stdin writes and a regression with a retained reader. That addresses the blocked write and the join. It does not claim the repair is already present in the committed head.

## Probe dispositions

P-1 ARCHIVE: HOLDS. Triage executed no probe. The proposed later regression remains unvalidated and is not required to establish the source defect.

## Coverage

Polling and retry behavior was inspected in source and not executed. That NOT_EXERCISED row is a coverage limit and stays visible. The decision does not depend on a runtime reproduction, because source and documented pipe rules establish the blocked write and the uncancelled join.

Saved positive evidence is INAPPLICABLE. Identity and readiness checks were inspected in source. CLI recovery commands are INAPPLICABLE beyond the inspected error mapping. Repository conventions were inspected; host lint and suites were not run.

Coverage limits that remain visible: Watson, Moriarty, recall, and probe triage were not performed; suites and the Rust preview were not executed; sequential review was not blind; a fresh checker context was unavailable; the fresh blind code pass was not performed.

## Decision

CHANGES_REQUIRED holds. F-1 is an open HIGH finding and a required repair. An open HIGH finding prevents READY. The head is therefore not merge-ready. F-2 and F-3 are follow-ups below HIGH severity. The path to READY is repair of F-1.

This is not BLOCKED: the defect is a required repair of the timeout guarantee, and ordinary verification and cleanup can still complete when Git reads proceed. It is not INVESTIGATION_REQUIRED: the mechanism is established by source.

Observed merge-gate items do not change this verdict. They also independently keep the pull request from being merge-ready while they remain incomplete.

Recommendation: issue as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
