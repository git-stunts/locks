# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: triage investigation, sole investigator.
Prior exposure: this pass ran in the front-office context after identity advance. The prior cases `pr-534-86fd04f-r1` and `pr-534-9f61148-r2` and their findings were available. Fresh contexts were unavailable. Watson and Moriarty were not commissioned.

## Reading and execution basis

Read at `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`: committed `crates/git-locks-core/src/git.rs`, `crates/git-locks-core/src/git/bounded_tests.rs`, `crates/git-locks-core/src/unix/pipe.rs`, `crates/git-locks-core/src/publish.rs`, `crates/git-locks-core/src/bin/git-locks-preview/with.rs`, `CHANGELOG.md`, `Cargo.toml`, the pull request body, review threads, rust-core logs for the intermediate head `cc8bff800905d5bf02d45ae4859580c5d549caeb`, and the prior case papers.

Review basis: DELTA_ANCESTOR. `9f61148729a9e44787de4711cbd2270f1c01ea6c` is an ancestor of the sealed head. `git diff 9f61148729a9e44787de4711cbd2270f1c01ea6c..1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` changes `write_pipe`, `unix/pipe.rs`, and `bounded_tests.rs`.

Not executed in this case: clock suite, wrapper suites, Rust preview, bounded Git probes, and `deadline_returns_while_external_stdin_reader_retains_the_pipe`. Triage uses source inspection. CI, hosted-fast, and earlier receipts are REPORTED observations of merge-gate state.

Coverage limit: files unchanged by the delta were rechecked only where prior findings, touched contracts, callers, or acceptance claims required it. A full re-review of the pull request against `origin/main` was not repeated.

## Claims

H-C-1: Bash verification and cleanup snapshot reads run under the 10-second Git budget.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: the delta does not change Bash budget files. `bin/git-locks` is unchanged from the prior examined heads.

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
Evidence: the delta does not change `with.rs`. Batch reads and path hashing still use `run_with_input`, which uses the budgeted bounded runner when a budget is present.

H-C-6: Bounded Rust Git I/O returns at the deadline when a writer remains on stdout or stderr.
Assessment: SUPPORTED as source correspondence for the output workers. Basis: SOURCE.
Evidence: output workers still wait in `pipe_ready` for `POLLIN` or cancellation. The delta does not change `drain`.

H-C-7: Bounded Rust stdin writes cannot outlive the deadline when a reader remains open.
Assessment: SUPPORTED as source correspondence for the repaired write path. Basis: SOURCE, INFERENCE.
Evidence: bounded `write_pipe` now marks child stdin nonblocking, waits in `pipe_ready`, and retries `WouldBlock` and `Interrupted` through that cancellable wait. A nonblocking write returns rather than waiting for space. After the deadline, dropping the cancellation writer wakes `poll`. The deadline path still joins the writer. Runtime of the retained-reader regression was not executed here.
Limits: source correspondence does not establish the runtime return. The new regression is present and was not run in this case.

H-C-8: The sealed head merges cleanly with `origin/main` and keeps the budget behavior.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED identity checks.
Evidence: `git merge-tree --write-tree origin/main 1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50` produced tree `f6d3eb659c16f0bee466aff2ca6bdf9362a89608`, which matches the sealed head tree.

H-C-9: The committed `bin/git-locks` matches the assembled library sources.
Assessment: SUPPORTED. Basis: EXECUTED assembly into the case store, compared with the committed file.
Evidence: assembly output sha256 `89a16742bea19fb43f329ee6ef4d21bb7a48d5bbe79f4f160c0465c4c3d52966` matches the committed executable.

H-C-10: A cancellation-pipe setup failure before Git starts is reported as `Bounded::Spawn`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `run_bounded` still maps `io::pipe()` failure to `Bounded::Spawn` before `command.spawn()`. The delta does not change that mapping.

H-C-11: Publication treats a pre-spawn cancellation-pipe failure as a known startup failure.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE, INFERENCE.
Evidence: `publish` still maps `Bounded::Spawn` to `Publication::Failed` and `Bounded::Io` to `Publication::Uncertain`.

H-C-12: Failures after Git starts remain `Bounded::Io` or `Bounded::Deadline`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: later I/O failures still map to `Bounded::Io`. A deadline kill still returns `Bounded::Deadline`.

H-C-13: The prior HIGH finding F-1 is repaired at this head.
Assessment: SUPPORTED as source correspondence for the blocking-write mechanism. Basis: SOURCE, INFERENCE.
Evidence: the blocking `stdin.write` after `POLLOUT` is now a nonblocking write. `WouldBlock` returns to `pipe_ready`, which observes cancellation. The regression retains a stdin reader outside the process group and requires `Bounded::Deadline` within 2 seconds.
Limits: the regression was not executed in this case. rust-core for this head was still in progress at observation.

H-C-14: The stdin-retain fixture PID conversion satisfies `clippy::cast_possible_wrap`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `bounded_tests.rs` line 230 uses `i32::try_from(u32::from_be_bytes(pid))`. The intermediate head `cc8bff800905d5bf02d45ae4859580c5d549caeb` used `as i32`, and rust-core failed on that cast. This head replaces that cast.

## Findings

H-F-1: A bounded Rust stdin write can block after `POLLOUT`, and deadline cancellation does not wake that write.
Status: WITHDRAWN at this head as a source repair of the original mechanism. Basis: SOURCE, INFERENCE.
The original finding remains historical for `86fd04f446354b5bf7619bdf4c754b66b6dbb274` and `9f61148729a9e44787de4711cbd2270f1c01ea6c`.
Evidence: `write_pipe` lines 477-493; `unix/pipe.rs` lines 7-16; `bounded_tests.rs` lines 180-264.

H-F-2: The Unreleased changelog entry names only the Bash wrapper. The same change also applies the budget to Rust preview verification and cleanup reads.
Status: CONFIRMED. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `CHANGELOG.md` line 7 is unchanged.

H-F-3: The pull request body cites verification for earlier heads, not `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`.
Status: CONFIRMED. Severity: INFORMATIONAL. Disposition candidate: FOLLOW_UP.
Evidence: pull request body sha256 `ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1`.

H-F-4: The stdin-retain regression cast `u32` to `i32`, and rust-core clippy failed with `cast_possible_wrap`.
Status: WITHDRAWN at this head. The cast is replaced by `i32::try_from`. Basis: SOURCE, REPORTED.
Evidence: intermediate rust-core log for `cc8bff800905d5bf02d45ae4859580c5d549caeb`; `bounded_tests.rs` line 230 at the sealed head.

H-F-5: The new regression reads the wall clock, sleeps, and asserts an elapsed-time bound.
Status: CONFIRMED as a convention departure. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `bounded_tests.rs` uses `Instant::now`, `thread::sleep`, and `elapsed < Duration::from_secs(2)`. Existing bounded tests already call `Instant::now`. The departure does not by itself lose the timeout guarantee.

The repaired timeout guarantee is a material invariant with a feasible regression. That regression was not executed in this triage. rust-core for this head had not finished when observed. Those facts leave the runtime return unverified here.

## Coverage limits

Suites, the Rust preview, and the stall fixtures were not executed. Sequential review was not blind. Fresh contexts were unavailable.

Stateful rows: polling and deadline behavior were inspected in source. Runtime outcome pairs, remaining budget near expiry, and the retained stdin reader were not exercised. Saved positive evidence is inapplicable to this budget change. Identity and readiness decisions were inspected at the budget flag, budgeted source, pipe readiness checks, nonblocking stdin writes, and the Spawn versus Io classification. CLI recovery commands are inapplicable beyond the inspected error mapping. Repository conventions were inspected in source; host lint and suites were not run.

The fresh blind code pass was not performed. This delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable.

Merge-gate observations, recorded as REPORTED state rather than as the Baker Street verdict: required CI run `48945896193` for this head was in progress; rust-core for this head was in progress; hosted-fast for this head was not confirmed; the Footprint comment names head `1c3d79e7d9d80eb7b8323308f2f83a5ffa564d50`; the F-1 review thread is resolved; CodeRabbit `CHANGES_REQUESTED` remains on the pull request; the CodeRabbit cancellation-pipe thread is resolved.
