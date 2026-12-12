# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: triage investigation, sole investigator.
Prior exposure: this pass ran in the front-office context after the current head was sealed. The prior cases `pr-534-86fd04f-r1`, `pr-534-9f61148-r2`, and `pr-534-cc8bff8-r3` and their findings were available. Fresh contexts were unavailable. Watson and Moriarty were not commissioned.

## Reading and execution basis

Read at `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`: committed `crates/git-locks-core/src/git.rs`, `crates/git-locks-core/src/unix/pipe.rs`, `crates/git-locks-core/src/git/bounded_tests.rs`, `crates/git-locks-core/src/publish.rs`, `crates/git-locks-core/src/lib.rs`, `crates/git-locks-core/src/bin/git-locks-preview/with.rs`, `CHANGELOG.md`, `CONTRIBUTING.md`, workspace `Cargo.toml`, `bin/git-locks`, the pull request body, review threads, CI job `rust-core` for this head, the hosted-fast receipt for this head, and the prior case papers.

Review basis: DELTA_ANCESTOR. `cc8bff800905d5bf02d45ae4859580c5d549caeb` is the parent of the sealed head. `git diff cc8bff800905d5bf02d45ae4859580c5d549caeb..1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` changes one line in `bounded_tests.rs`. The F-1 repair in `write_pipe` and `unix/pipe.rs` is unchanged from the parent head and was rechecked.

Not executed in this case: clock suite, wrapper suites, Rust preview, bounded Git probes, and the new regression. Triage uses source inspection. CI, hosted-fast, and earlier receipts are REPORTED observations.

Coverage limit: files unchanged by the delta were rechecked only where prior findings, touched contracts, callers, or acceptance claims required it. A full re-review of the pull request against `origin/main` was not repeated.

Claims about the sealed head use committed blobs. The worktree matched those blobs at seal.

The requested head `cc8bff800905d5bf02d45ae4859580c5d549caeb` is historical. This testimony covers the current head after that identity advance.

## Claims

H-C-1: Bash verification and cleanup snapshot reads run under the 10-second Git budget.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `with_verify` and `with_cleanup` still call `GIT_ADMISSION_BUDGET=1 snapshot`. The delta does not change those files. The assembled `bin/git-locks` matches the committed executable.

H-C-2: A verification timeout is reported as `store-read` naming the budget, with `with-failed` reason `verification` and exit 125, and the command does not launch.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: the delta does not change the Bash verification mapping.

H-C-3: A cleanup timeout is reported as `store-read` naming the budget, with `with-failed` reason `cleanup` and exit 125.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: the delta does not change the Bash cleanup mapping.

H-C-4: Bash staging and capture keep inherited descriptors from holding the budgeted caller on a pipe.
Assessment: SUPPORTED as source correspondence for the Bash paths. Basis: SOURCE.
Evidence: the delta does not change Bash capture or staging.

H-C-5: The Rust preview uses one budgeted source for admission, reverification, renewal, and release.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `budgeted` still clones the store with `with_read_budget(GIT_BUDGET, monotonic)`. `source` is `Traced::new(&budgeted_store, environment)`. `admit`, `reverify`, and `release` use that source. The delta does not change `with.rs`.

H-C-6: Bounded Rust Git I/O returns at the deadline when a writer remains on stdout or stderr.
Assessment: SUPPORTED as source correspondence for the output workers. Basis: SOURCE.
Evidence: output workers still wait in `pipe_ready` for `POLLIN` or cancellation. The delta does not change `drain`.

H-C-7: Bounded Rust stdin writes cannot outlive the deadline when a reader remains open.
Assessment: SUPPORTED as source correspondence for the Unix bounded path, with reported runtime of the retained-reader regression. Basis: SOURCE, INFERENCE, REPORTED.
Evidence: when a cancellation reader is present, `write_pipe` calls `set_nonblocking` on the child stdin descriptor, waits in `pipe_ready` for `POLLOUT`, and writes at most 512 bytes. A `WouldBlock` result retries through `pipe_ready`. A nonblocking pipe write returns `WouldBlock` or a partial count instead of waiting for free space. Cancellation wakes `pipe_ready`. After the deadline, the runner drops `cancel_writer` and joins the writer. CI job `rust-core` for this head ran `deadline_returns_while_external_stdin_reader_retains_the_pipe` and reported `ok`.

H-C-8: The sealed head merges cleanly with `origin/main` and keeps the budget behavior.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED identity checks.
Evidence: `git merge-tree --write-tree origin/main HEAD` produced tree `f6d3eb659c16f0bee466aff2ca6bdf9362a89608`, which matches the sealed head tree. The delta does not change Bash budget files.

H-C-9: The committed `bin/git-locks` matches the assembled library sources.
Assessment: SUPPORTED. Basis: EXECUTED assembly into the case store, compared with the committed file.
Evidence: assembly output sha256 `89a16742bea19fb43f329ee6ef4d21bb7a48d5bbe79f4f160c0465c4c3d52966` matches `bin/git-locks`.

H-C-10: A cancellation-pipe setup failure before Git starts is reported as `Bounded::Spawn`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: on Unix, when a bound is present, `run_bounded` creates the cancellation pipe with `io::pipe().map_err(Bounded::Spawn)?` before `command.spawn()`. The delta does not change that mapping.

H-C-11: Publication treats a pre-spawn cancellation-pipe failure as a known startup failure.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE, INFERENCE.
Evidence: `publish` maps `Bounded::Spawn` to `Publication::Failed("cannot run git update-ref: ...")`. It maps `Bounded::Io` to `Publication::Uncertain("lost contact with git update-ref: ...")`. `migrate` maps `Bounded::Spawn` to `Migration::Transaction` and `Bounded::Io` to `Migration::Uncertain`.

H-C-12: Failures after Git starts remain `Bounded::Io` or `Bounded::Deadline`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: missing pipes after spawn, wait errors, reader join errors, and stdin completion errors still map to `Bounded::Io`. A deadline kill still returns `Bounded::Deadline`. A `set_nonblocking` failure returns from `write_pipe` and becomes `Bounded::Io` on the success path.

H-C-13: The prior HIGH finding F-1 remains repaired at this head.
Assessment: SUPPORTED as source correspondence, with reported regression execution. Basis: SOURCE, INFERENCE, REPORTED.
Evidence: committed `write_pipe` still marks stdin nonblocking before the write loop and retries `WouldBlock` through the cancellable poll. `unix/pipe.rs` documents that `POLLOUT` promises one writable byte and that callers must use a nonblocking descriptor. The retained-reader regression is present. CI `rust-core` reported that regression as `ok`.

H-C-14: The added regression compiles under the crate lint gate used by `rust-core`.
Assessment: SUPPORTED. Basis: SOURCE, REPORTED.
Evidence: committed `bounded_tests.rs` line 230 converts the fixture PID with `i32::try_from(u32::from_be_bytes(pid)).expect("fixture pid fits i32")`. CI job `rust-core` for this head ran `cargo clippy --locked --workspace --all-targets -- -D warnings`, finished the Clippy check, then ran the crate tests. The job conclusion was success.

H-C-15: The regression `deadline_returns_while_external_stdin_reader_retains_the_pipe` passes at this head.
Assessment: SUPPORTED as a reported CI observation. Basis: REPORTED.
Evidence: `rust-core` job `150541636101` logged `test git::bounded_tests::deadline_returns_while_external_stdin_reader_retains_the_pipe ... ok`. This case did not execute the test.

H-C-16: Prior finding F-4 is repaired at this head.
Assessment: SUPPORTED. Basis: SOURCE, REPORTED.
Evidence: the wrapping cast is absent. Clippy completed under `-D warnings`. The crate tests compiled and ran, including the new regression.

## Findings

H-F-1: A bounded Rust stdin write can block after `POLLOUT`, and deadline cancellation does not wake that write.
Status: the mechanism is absent at this head. The prior finding remains repaired in source. Basis: SOURCE, INFERENCE, REPORTED.
Evidence: `crates/git-locks-core/src/git.rs` lines 471-496; `crates/git-locks-core/src/unix/pipe.rs` lines 6-21; `crates/git-locks-core/src/git/bounded_tests.rs` lines 180-264; `rust-core` log line for the retained-reader regression.

H-F-2: The Unreleased changelog entry names only the Bash wrapper. The same change also applies the budget to Rust preview verification and cleanup reads.
Status: CONFIRMED. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `CHANGELOG.md` line 7 is unchanged.

H-F-3: The pull request body cites verification for earlier heads, not `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.
Status: CONFIRMED. Severity: INFORMATIONAL. Disposition candidate: FOLLOW_UP.
Evidence: the body still names earlier heads, including `302a1ca4ec789a6fcecfec42a5eea92397762704`.

H-F-4: The new regression casts a fixture process ID from `u32` to `i32`. Workspace Clippy denies `cast_possible_wrap`.
Status: the mechanism is absent at this head. The finding is repaired. Basis: SOURCE, REPORTED.
Evidence: committed line 230 uses `i32::try_from`. `rust-core` succeeded and ran the regression.

H-F-5: The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound.
Status: CONFIRMED as a convention departure. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `bounded_tests.rs` uses `Instant::now`, `thread::sleep`, and `elapsed < Duration::from_secs(2)`. Existing bounded tests already call `Instant::now`. The clock lint scans `test/`, not this Rust module. The departure does not by itself lose the timeout guarantee.

The PID conversion change introduces no new confirmed runtime defect. `try_from` refuses a value that does not fit `i32` instead of wrapping it.

## Coverage limits

Suites, the Rust preview, and the stall fixtures were not executed in this case. Sequential review was not blind. Fresh contexts were unavailable.

Stateful rows: polling and deadline behavior were inspected in source. The retained-reader regression was observed as a reported `rust-core` result. Runtime outcome pairs near expiry were not executed in this case. Saved positive evidence is inapplicable to this budget change. Identity and readiness decisions were inspected at the budget flag, budgeted source, pipe readiness checks, nonblocking stdin writes, and the Spawn versus Io classification. CLI recovery commands are inapplicable beyond the inspected error mapping. Repository conventions were inspected in source, assembled-binary comparison, `git diff --check`, and the reported `rust-core` result. Host lint and suites were not run here.

The fresh blind code pass was not performed. This delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable.

Merge-gate observations, recorded as REPORTED state rather than as the Baker Street verdict: `rust-core` succeeded on this head; `lint-and-test` was still in progress; hosted-fast run `48945892828` produced a passing receipt whose commit is `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` and whose summary is `test-tier: 30 suites in 143.3 s, 0 failed, 25 skipped`; the Footprint comment names head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`; review threads were resolved at the time of inspection; CodeRabbit `CHANGES_REQUESTED` remains on the pull request.
