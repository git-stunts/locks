# Current findings

Decision: READY for head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.

The requested examination of `cc8bff800905d5bf02d45ae4859580c5d549caeb` is historical. That head returned CHANGES_REQUIRED because F-4 remained an open required repair: the new regression cast a fixture process ID from `u32` to `i32`, and workspace Clippy denied `cast_possible_wrap`.

This examination is a DELTA_ANCESTOR review from `cc8bff800905d5bf02d45ae4859580c5d549caeb` to the current head. The delta converts the fixture PID with `i32::try_from`. This is the Baker Street verdict for merge readiness of the sealed current head. Merge authorization is excluded.

Round 1 returned CHANGES_REQUIRED at `86fd04f446354b5bf7619bdf4c754b66b6dbb274` because F-1 remained open. Round 2 returned CHANGES_REQUIRED at `9f61148729a9e44787de4711cbd2270f1c01ea6c` because F-1 remained open. The historical round 3 examination of `cc8bff800905d5bf02d45ae4859580c5d549caeb` found F-1 repaired in source and F-4 open.

## Required repairs

None remain open.

F-1 HIGH was repaired at `cc8bff800905d5bf02d45ae4859580c5d549caeb` and remains repaired here. Bounded stdin writes now mark the pipe nonblocking and retry `WouldBlock` through the cancellable poll, so a write after `POLLOUT` cannot block past cancellation. `unix/pipe.rs` documents that `POLLOUT` promises one writable byte.

F-4 MODERATE is repaired at this head. The fixture PID conversion no longer wraps. CI `rust-core` completed Clippy under `-D warnings` and ran the crate tests.

The prior `Bounded::Spawn` mapping for a cancellation-pipe setup failure remains.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | The Unreleased changelog entry names only the Bash wrapper. |
| F-3 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull request body cites verification for earlier heads. |
| F-5 | LOW | CONFIRMED | FOLLOW_UP | The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound. |

_Table 1. Open follow-up findings at the sealed head. None is a required repair for this decision._

F-2: `CHANGELOG.md` line 7 names the Bash wrapper. The Rust preview also uses the budgeted store for verification and cleanup reads.

F-3: The body cites receipts and reviews for earlier heads. This examination covers `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` directly.

F-5: `bounded_tests.rs` uses `Instant::now`, `thread::sleep`, and an elapsed-time bound. Existing bounded tests already call `Instant::now`. The clock lint scans `test/`, not this module.

## Checks that passed

Bounded `write_pipe` sets child stdin nonblocking when a cancellation reader is present, waits for `POLLOUT`, writes at most 512 bytes, and retries `WouldBlock` and `Interrupted` through `pipe_ready`.

The retained-reader regression `deadline_returns_while_external_stdin_reader_retains_the_pipe` is present. CI `rust-core` for this head reported it `ok`.

A cancellation-pipe setup failure before Git starts maps to `Bounded::Spawn`. Publication maps that result to `Publication::Failed`. Migration maps it to `Migration::Transaction`. Failures after Git starts remain `Bounded::Io` or `Bounded::Deadline`.

Bash verification and cleanup still call `GIT_ADMISSION_BUDGET=1 snapshot`. Budgeted snapshot reads capture Git output on a regular file. Batch input and hash names are staged before Git starts.

A Bash verification timeout maps to `store-read`, `with-failed` reason `verification`, and exit 125, and the command does not launch. A cleanup timeout maps to `store-read`, `with-failed` reason `cleanup`, and exit 125.

The Rust preview uses one budgeted source for admission, reverification, renewal, and release. Output workers return at the deadline when a writer remains on stdout or stderr.

`git merge-tree --write-tree origin/main HEAD` matches the sealed head tree. The assembled `bin/git-locks` matches the committed executable. `git diff --check origin/main...HEAD` passed.

Hosted-fast run `48945892828` produced a passing receipt for this head: `test-tier: 30 suites in 143.3 s, 0 failed, 25 skipped`.

## Checks that failed or remained unexamined

Suites and the Rust preview were not executed in this case. Sequential investigator passes were not blind. Watson, Moriarty, recall, and probe triage were not performed. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed.

Observed merge-gate items remain separate from this verdict. At examination, `lint-and-test` for this head was in progress, and CodeRabbit `CHANGES_REQUESTED` remained. The Footprint comment names this head. Review threads were resolved at inspection. Those items keep the pull request from being merge-ready until they clear. They do not change the Baker Street READY verdict.

## Evidence

- [Holmes testimony](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-4/holmes.md)
- [Decision check](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-4/checker.md)
- [Blind pass record](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-4/blind_pass.md)
- [Case file](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-4/case.md)

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
