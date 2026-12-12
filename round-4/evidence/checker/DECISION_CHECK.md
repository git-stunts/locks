# Decision check

Reviewer basis: SEQUENTIAL_SELF_CHECK.
Prior exposure: the same reviewer sealed the head, performed the triage Holmes pass, and prepared the draft case. The reviewer did not author the pull request. Prior findings from rounds 1 through 3 were visible.
Fresh checker context: unavailable.
Manner: plain.

Draft decision: READY for head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.

Claims about the sealed head use committed blobs. The historical case for `cc8bff800905d5bf02d45ae4859580c5d549caeb` is excluded from current HEAD claims.

## Decision obligations

C-1 Bash budget coverage: HOLDS as source correspondence. `with_verify` and `with_cleanup` call `GIT_ADMISSION_BUDGET=1 snapshot`. The delta does not change those files. Runtime was not executed.

C-2 verification timeout mapping: HOLDS as source correspondence. The delta does not change the Bash verification mapping.

C-3 cleanup timeout mapping: HOLDS as source correspondence. The delta does not change the Bash cleanup mapping.

C-4 Bash inherited descriptors: HOLDS as source correspondence. The delta does not change Bash capture or staging.

C-5 Rust budgeted source: HOLDS as source correspondence. Admission, reverification, and release use the traced budgeted store.

C-6 Rust output cancellation: HOLDS as source correspondence. Output workers wait in `pipe_ready`. Dropping `cancel_writer` wakes a worker blocked in `poll`.

C-7 Rust stdin cancellation: HOLDS as source correspondence for the repaired path, with reported regression execution. Committed `write_pipe` sets stdin nonblocking, writes at most 512 bytes after `POLLOUT`, and retries `WouldBlock` through `pipe_ready`. A nonblocking pipe write does not wait for free space. Cancellation wakes `pipe_ready`. The deadline path joins the writer after dropping `cancel_writer`. CI `rust-core` reported the retained-reader regression `ok`.

C-8 merge integration: HOLDS. The merge-tree result matches the sealed head tree. Budgeted snapshot calls remain.

C-9 assembled executable: HOLDS. Assembly into the case store matched `bin/git-locks`.

C-10 cancellation-pipe Spawn mapping: HOLDS. Committed `run_bounded` maps `io::pipe()` failure to `Bounded::Spawn` before `command.spawn()`.

C-11 publication classification: HOLDS. `publish` maps `Bounded::Spawn` to `Publication::Failed` and `Bounded::Io` to `Publication::Uncertain`.

C-12 post-start failures: HOLDS. Later I/O failures remain `Bounded::Io`. A deadline kill remains `Bounded::Deadline`.

C-13 F-1 repaired: HOLDS. The blocking post-`POLLOUT` write is absent. The added regression names the retained-reader deadline contract.

C-14 regression compiles under rust-core: HOLDS. Committed line 230 uses `i32::try_from`. Reported `rust-core` completed Clippy under `-D warnings` and compiled the crate tests.

C-15 regression passes: HOLDS as a reported CI observation. `rust-core` logged the retained-reader regression as `ok`. This case did not execute the test.

C-16 F-4 repaired: HOLDS. The wrapping cast is absent. `rust-core` succeeded.

## Material reassurances

The claim that Bash applies the budget to verification and cleanup reads holds for the inspected call sites and assembled executable.

The claim that Rust output cancellation returns when an external writer remains holds for workers blocked in `poll`.

The claim that bounded Rust stdin writes cannot block past cancellation holds for the nonblocking write and `WouldBlock` retry, and the reported regression supports the retained-reader deadline return.

The claim that a pre-spawn cancellation-pipe failure is a known startup failure holds for the publication and migration mappings.

The claim that F-4 is repaired holds for the `try_from` conversion and the reported `rust-core` success.

## Required repairs

No REQUIRED_REPAIR finding remains open.

F-1 is WITHDRAWN after repair. It is not a remaining required repair.

F-4 is WITHDRAWN after repair. It is not a remaining required repair.

F-2, F-3, and F-5 are FOLLOW_UP findings below HIGH severity. They do not prevent READY.

## Probe dispositions

P-1 PROMOTE: HOLDS as a destination for the maintained regression. The oracle follows the deadline-return contract: a retained external stdin reader must not keep the bounded call from returning `Bounded::Deadline`. The test is present. CI `rust-core` reported it `ok`. Mutation calibration was not performed. That incomplete validation is a coverage limit. It does not leave a required repair open.

## Coverage

Polling and retry behavior was inspected in source. The retained-reader regression was observed as a reported `rust-core` result. Local non-execution remains a coverage limit and stays visible. The decision does not depend on a local runtime reproduction, because source, documented pipe rules, and the reported regression establish the repaired write.

Saved positive evidence is INAPPLICABLE. Identity and readiness checks were inspected in source. CLI recovery commands are INAPPLICABLE beyond the inspected error mapping. Repository conventions were inspected; host lint and suites were not run. The reported `rust-core` success is REPORTED CI evidence.

Coverage limits that remain visible: Watson, Moriarty, recall, and probe triage were not performed; suites and the Rust preview were not executed in this case; sequential review was not blind; a fresh checker context was unavailable; the fresh blind code pass was not performed.

## Decision

READY holds for the Baker Street verdict. No open CRITICAL or HIGH finding remains. No required repair remains. F-2, F-3, and F-5 are follow-ups below HIGH severity.

This is not CHANGES_REQUIRED: the earlier F-4 required repair is withdrawn after the conversion change and the reported `rust-core` success.

This is not BLOCKED: no demonstrated disqualifier prevents essential intended use.

This is not INVESTIGATION_REQUIRED: the repaired write is established by source, and the maintained regression was reported `ok` by `rust-core`.

Observed merge-gate items do not change this verdict. They independently keep the pull request from being merge-ready while `lint-and-test` remains incomplete and CodeRabbit `CHANGES_REQUESTED` remains.

Recommendation: issue as drafted.

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
