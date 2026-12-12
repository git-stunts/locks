# Current findings

Decision: CHANGES_REQUIRED for head `86fd04f446354b5bf7619bdf4c754b66b6dbb274`.

This examination covers the pull request change against `origin/main` and the merge of `origin/main` into `fix/533-wrapper-read-budgets`. The review basis is FULL. No local prior case exists for `ab53ad47ccfeaa60694266fa30f258b9ccebbf14`. This is the Baker Street verdict only.

## Required repairs

F-1 HIGH CONFIRMED REQUIRED_REPAIR. Bounded Rust stdin writes wait for `POLLOUT`, then perform a blocking write of up to 512 bytes. On Linux, a write can block after `POLLOUT` when the pipe has some free space but not enough for the requested bytes. Cancellation wakes a worker blocked in `poll`. It does not interrupt a blocked write. After the deadline, the runner joins the writer. If a reader remains open and stops consuming, verification or cleanup can wait past the 10-second budget and fail to report the timeout.

Evidence: `crates/git-locks-core/src/git.rs` lines 327-336 and 471-492; `crates/git-locks-core/src/unix/pipe.rs` lines 6-41.

Repair R-1: make bounded stdin writes unable to block past cancellation, and join the writer only after it can finish. Add a regression that retains a stdin reader outside the process group and requires the bounded call to return at the deadline.

Path to READY: complete R-1 for F-1.

## Follow-up findings

| ID | Severity | Status | Disposition | Finding |
| --- | --- | --- | --- | --- |
| F-2 | LOW | CONFIRMED | FOLLOW_UP | The Unreleased changelog entry names only the Bash wrapper. |
| F-3 | INFORMATIONAL | CONFIRMED | FOLLOW_UP | The pull request body cites verification for earlier heads. |

_Table 1. Open follow-up findings at the sealed head. Neither is a required repair for this decision._

F-2: `CHANGELOG.md` line 7 names the Bash wrapper. The Rust preview also uses the budgeted store for verification and cleanup reads.

F-3: The body cites receipts and reviews for earlier heads. This examination covers `86fd04f446354b5bf7619bdf4c754b66b6dbb274` directly.

## Checks that passed

Bash verification and cleanup call `GIT_ADMISSION_BUDGET=1 snapshot`. Budgeted snapshot reads capture Git output on a regular file. Batch input and hash names are staged before Git starts.

A Bash verification timeout maps to `store-read`, `with-failed` reason `verification`, and exit 125, and the command does not launch. A cleanup timeout maps to `store-read`, `with-failed` reason `cleanup`, and exit 125.

The Rust preview uses one budgeted source for admission, reverification, renewal, and release. Output workers return at the deadline when a writer remains on stdout or stderr.

`git merge-tree --write-tree origin/main HEAD` matches the sealed head tree. The assembled `bin/git-locks` matches the committed executable. `git diff --check origin/main...HEAD` passed.

## Checks that failed or remained unexamined

F-1 remains open. Bounded Rust stdin writes can block past cancellation.

Suites and the Rust preview were not executed in this case. Sequential investigator passes were not blind. Watson, Moriarty, recall, and probe triage were not performed. A fresh checker context was unavailable; the decision check used sequential self-check. The fresh blind code pass was not performed.

CI completion, unresolved threads, footprint currency, and a fast-tier receipt for this head remain repository merge-gate items outside this verdict.

## Evidence

- [Holmes testimony](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-1/holmes.md)
- [Decision check](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-1/checker.md)
- [Blind pass record](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-1/blind_pass.md)
- [Case file](https://github.com/git-stunts/locks/blob/baker-street/pr-534/round-1/case.md)

Valid only for the recorded artifacts, environment, and examined scope. Reassess affected claims when these change.
