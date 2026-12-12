# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: triage investigation, sole investigator.
Prior exposure: this pass ran in the front-office context after the head was sealed. Fresh contexts were unavailable. Watson and Moriarty were not commissioned.

## Reading and execution basis

Read at `86fd04f446354b5bf7619bdf4c754b66b6dbb274`: `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/decisions/reservation-lifecycle.md`, `docs/decisions/merge-review.md`, `lib/020-errors.sh`, `lib/030-time-refs-records.sh`, `lib/035-path-hashes.sh`, `lib/040-the-store.sh`, `lib/050-the-snapshot.sh`, `lib/055-record-validation.sh`, `lib/057-state-invariants.sh`, `lib/060-the-transition-plan.sh`, `lib/160-with.sh`, `bin/git-locks`, `crates/git-locks-core/src/bin/git-locks-preview/with.rs`, `crates/git-locks-core/src/git.rs`, `crates/git-locks-core/src/git/bounded_tests.rs`, `crates/git-locks-core/src/unix/pipe.rs`, `crates/git-locks-core/src/lib.rs`, `crates/git-locks-core/src/read.rs`, `crates/git-locks-core/src/acquire.rs`, `test/test-clock.py`, issues #532 and #533, and the pull request body.

Review basis: FULL. No local prior case exists for `ab53ad47ccfeaa60694266fa30f258b9ccebbf14`. The sealed head is the merge of that tip with `origin/main` `6559cfd54d3b7d0709d3c3b3a30ebe89a500d03b`.

Not executed in this case: clock suite, wrapper suites, Rust preview, and bounded Git probes. Triage uses source inspection. Prior review comments and receipts on earlier heads are REPORTED.

## Claims

H-C-1: Bash verification and cleanup snapshot reads run under the 10-second Git budget.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `with_verify` calls `GIT_ADMISSION_BUDGET=1 snapshot`. `with_cleanup` does the same after an optional test-clock check. `g` selects `admission_git_within_budget` when that flag is set. Budgeted snapshot reads use `capture_text_at`. `snapshot_batch` stages sorted unique object IDs to a file before `g cat-file --batch`. Budgeted `hash_paths` writes names to a file, then captures `hash-object --no-filters --stdin-paths`. The assembled `bin/git-locks` matches the library sources and contains both budgeted snapshot calls.

H-C-2: A verification timeout is reported as `store-read` naming the budget, with `with-failed` reason `verification` and exit 125, and the command does not launch.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: `admission_git_within_budget` writes the budget diagnostic to stderr and returns 2. Snapshot failures call `store_error`, which prints `store-read` and exits 2. `cmd_with` captures `with_verify`, prints its output, emits `with-failed verification` when the status is not 1, sets status 125, and launches only when verification returns 0. The clock tests assert this shape. Those tests were not run in this case.

H-C-3: A cleanup timeout is reported as `store-read` naming the budget, with `with-failed` reason `cleanup` and exit 125.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: cleanup snapshot failure exits 2 from the captured `with_cleanup`. `cmd_with` emits `with-failed cleanup` when the status is neither 0 nor 125, and sets status 125. When the test clock is enabled, cleanup samples `system_now_v` before the snapshot and returns 2 if that sample fails.

H-C-4: Bash staging and capture keep inherited descriptors from holding the budgeted caller on a pipe.
Assessment: SUPPORTED as source correspondence for the Bash paths. Basis: SOURCE.
Evidence: budgeted metadata reads capture Git output on a regular file. Batch input is fully written before Git starts. Hash names are fully written before Git starts. A names-file staging failure removes the scratch directory and reports one `store-read` error. The clock tests retain regular-file capture descriptors across wrapper exit for Bash. Those tests were not run here.

H-C-5: The Rust preview uses one budgeted source for admission, reverification, renewal, and release.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `budgeted` clones the store with `with_read_budget(GIT_BUDGET, monotonic)`. `source` is `Traced::new(&budgeted_store, environment)`. `admit`, `reverify`, `run_owned` renewal, and `release` use that source. `GIT_BUDGET` is 10 seconds. `read_state` and `hash_paths` use the store runner, which carries the read budget. Batch reads use `run_with_input(["cat-file","--batch"], input)`. Path hashing uses `run_with_input(["hash-object","--no-filters","--stdin-paths"], list)`.

H-C-6: Bounded Rust Git I/O returns at the deadline when a writer remains on stdout or stderr.
Assessment: SUPPORTED as source correspondence for the output workers. Basis: SOURCE.
Evidence: bounded runs create a cancellation pipe. Output workers wait in `pipe_ready` for `POLLIN` or cancellation. At the deadline the runner drops `cancel_writer`, waits for the child, and joins the workers. Closing the cancellation writer wakes a worker blocked in `poll`. The Linux unit test retains an external stderr writer and expects `Bounded::Deadline`. That test was not run here.

H-C-7: Bounded Rust stdin writes cannot outlive the deadline when a reader remains open.
Assessment: REFUTED as a general guarantee. Basis: SOURCE, INFERENCE.
Evidence: `write_pipe` waits in `pipe_ready` for `POLLOUT`, then calls blocking `stdin.write` of up to 512 bytes. On Linux, `POLLOUT` means writing is possible, and a write larger than the available pipe space still blocks unless `O_NONBLOCK` is set. A blocking write of at most `PIPE_BUF` bytes may block if there is not room for those bytes immediately. This crate does not set the child stdin pipe nonblocking. Cancellation wakes `poll`. It does not interrupt a blocked `write`. After the deadline, the runner joins the writer. If a reader remains open and does not consume the remaining bytes, that join can wait past the budget. The output workers avoid the corresponding wait by staying in cancellable `poll` until data is ready, then reading what is available.

H-C-8: The merge of `origin/main` preserves the budget change and the integrated main changes.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED identity checks.
Evidence: `git merge-tree --write-tree origin/main HEAD` produced tree `24d16e02470623a946aff85b6372a89963f260aa`, which matches the sealed head tree. The merge from `ab53ad47ccfeaa60694266fa30f258b9ccebbf14` changed `CHANGELOG.md`, `bin/git-locks`, `lib/050-the-snapshot.sh`, and `lib/160-with.sh` among the pull request files. Rust budget files are unchanged from that prior tip. `refs_under` keeps the main change that returns 1 when `printf` fails. `with_verify` and `with_cleanup` keep the budgeted snapshot calls. The changelog union keeps the #533 line and the main entries, with no duplicate of that line. `git diff --check origin/main...HEAD` passed. `git diff --check ab53ad4..HEAD` reported a trailing blank line in `scripts/evidence_integrity.py`, which is present on `origin/main`.

H-C-9: The committed `bin/git-locks` matches the assembled library sources.
Assessment: SUPPORTED. Basis: EXECUTED assembly into the case store, compared with the committed file.
Evidence: assembly output sha256 `89a16742bea19fb43f329ee6ef4d21bb7a48d5bbe79f4f160c0465c4c3d52966` matches `bin/git-locks`.

## Findings

H-F-1: A bounded Rust stdin write can block after `POLLOUT`, and deadline cancellation does not wake that write. If a reader remains open, joining the writer can keep verification or cleanup from returning within the Git budget.
Status: CONFIRMED by source and platform pipe rules. Basis: SOURCE, INFERENCE.
Severity: HIGH. A hang past the budget loses the essential timeout guarantee and can prevent guarded cleanup after a verification stall.
Origin: INTRODUCED.
Disposition candidate: REQUIRED_REPAIR.
Evidence: `crates/git-locks-core/src/git.rs` lines 327-336 and 471-492; `crates/git-locks-core/src/unix/pipe.rs` lines 6-8 and 9-41. Linux `poll(2)` states that a write larger than the available space in a pipe still blocks unless `O_NONBLOCK` is set. Linux `pipe(7)` states that a blocking write of at most `PIPE_BUF` bytes may block if there is not room for those bytes immediately. The comment that limiting writes to `PIPE_BUF` avoids blocking after poll reports space does not match that rule. `PIPE_BUF` is the atomic-write size, and its POSIX minimum is 512.

H-F-2: The Unreleased changelog entry names only the Bash wrapper. The same change also applies the budget to Rust preview verification and cleanup reads.
Status: CONFIRMED. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `CHANGELOG.md` line 7.

H-F-3: The pull request body cites verification for earlier heads, not `86fd04f446354b5bf7619bdf4c754b66b6dbb274`.
Status: CONFIRMED. Severity: INFORMATIONAL. Disposition candidate: FOLLOW_UP.
Evidence: pull request body.

## Coverage limits

Suites, the Rust preview, and the stall fixtures were not executed. Sequential review was not blind. Fresh contexts were unavailable.

Stateful rows: polling and deadline behavior were inspected in source. Runtime outcome pairs were not exercised. Saved positive evidence is inapplicable to this budget change. Identity and readiness decisions were inspected at the budget flag, budgeted source, and pipe readiness checks. CLI recovery commands are inapplicable beyond the lifecycle error mapping inspected in source. Repository conventions were inspected in source; host lint and suites were not run.

The fresh blind code pass was not performed. This is the first local sealed case for this head. Earlier reviews exist as pull request comments. A fresh context was unavailable.
