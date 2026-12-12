# Current findings

Decision: READY for head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.

The examination of `9f61148729a9e44787de4711cbd2270f1c01ea6c` is historical. That head returned CHANGES_REQUIRED because F-1 remained open. Before that verdict was issued, the pull request head advanced through `cc8bff800905d5bf02d45ae4859580c5d549caeb` to `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.

This examination is a DELTA_ANCESTOR review from `9f61148729a9e44787de4711cbd2270f1c01ea6c`. The later commits mark bounded stdin nonblocking, retry `WouldBlock` through the cancellable poll, add a retained-reader regression, and convert the fixture pid with `i32::try_from`. This is the Baker Street verdict for the examined behavior of the sealed head. Merge authorization is excluded.

## Required repairs

No open required repair remains at this head.

F-1 HIGH is withdrawn as a source repair. Bounded `write_pipe` marks child stdin nonblocking before the write loop. A write that cannot proceed returns `WouldBlock` and retries through `pipe_ready`. Cancellation wakes that wait. rust-core job `150541636101` ran `deadline_returns_while_external_stdin_reader_retains_the_pipe` and recorded `ok`.

F-4 MODERATE is withdrawn at this head. The intermediate head `cc8bff800905d5bf02d45ae4859580c5d549caeb` cast a fixture pid from `u32` to `i32`, and rust-core failed `clippy::cast_possible_wrap`. This head uses `i32::try_from`. rust-core clippy for this head completed successfully.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | The Unreleased changelog entry names only the Bash wrapper. |
| F-3 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull request body cites verification for earlier heads. |
| F-5 | LOW | CONFIRMED | FOLLOW_UP | The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-2: `CHANGELOG.md` line 7 names the Bash wrapper. The Rust preview also uses the budgeted store for verification and cleanup reads.

F-3: The body cites receipts and reviews for earlier heads. This examination covers `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` directly.

F-5: `bounded_tests.rs` uses `Instant::now`, `thread::sleep`, and `elapsed < Duration::from_secs(2)`. Existing bounded tests already call `Instant::now`. The clock lint scans `test/` and does not scan this Rust file.

## Checks that passed

The cancellation-pipe setup failure still maps to `Bounded::Spawn`. Publication maps that result to `Publication::Failed`. Migration maps it to `Migration::Transaction`. Failures after Git starts remain `Bounded::Io` or `Bounded::Deadline`.

Bash verification and cleanup still call `GIT_ADMISSION_BUDGET=1 snapshot`. Budgeted snapshot reads capture Git output on a regular file. Batch input and hash names are staged before Git starts.

A Bash verification timeout maps to `store-read`, `with-failed` reason `verification`, and exit 125, and the command does not launch. A cleanup timeout maps to `store-read`, `with-failed` reason `cleanup`, and exit 125.

The Rust preview uses one budgeted source for admission, reverification, renewal, and release. Output workers return at the deadline when a writer remains on stdout or stderr.

Bounded stdin writes are nonblocking. rust-core for this head ran the retained-reader regression and the surrounding bounded Git tests, and recorded them as ok. The library unit tests reported 27 passed, 0 failed, and 1 ignored.

`git merge-tree --write-tree origin/main 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` matches the sealed head tree. The assembled `bin/git-locks` matches the committed executable. `git diff --check origin/main...HEAD` passed.

The hosted-fast receipt for this head records commit `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`, exit code 0, and `test-tier: 30 suites in 143.3 s, 0 failed, 25 skipped`.

The CodeRabbit thread for the cancellation-pipe classification is resolved. The F-1 review thread is resolved.

## Checks that failed or remained unexamined

This case did not execute the retained-reader regression locally. Darwin runtime was not observed. Suites and the Rust preview were not executed in this case. Sequential investigator passes were not blind. Watson, Moriarty, recall, and probe triage were not performed. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed.

The full rust-core log is retained in the case store and omitted from the public archive because it contains runner home paths. The filed excerpt keeps the format, clippy, bounded-test, and result lines.

READY is the Baker Street verdict for the examined behavior. The head is not merge-ready while repository merge-gate items remain incomplete. At issue preparation, CI run `48945896193` was still in progress, and CodeRabbit `CHANGES_REQUESTED` remained. Merging remains with the reviewer or code owner after the other requirements are met.

## Evidence

- [Holmes testimony](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-3/holmes.md)
- [Decision check](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-3/checker.md)
- [Blind pass record](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-3/blind_pass.md)
- [Case file](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-3/case.md)

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
