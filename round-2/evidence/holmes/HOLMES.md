# Holmes testimony

Role: Holmes.
Manner: plain.
Phase: triage investigation, sole investigator.
Prior exposure: this pass ran in the front-office context after the head was sealed. The prior case `pr-534-86fd04f-r1` and its findings were available. Fresh contexts were unavailable. Watson and Moriarty were not commissioned.

## Reading and execution basis

Read at `9f61148729a9e44787de4711cbd2270f1c01ea6c`: `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/decisions/reservation-lifecycle.md`, `lib/035-path-hashes.sh`, `lib/050-the-snapshot.sh`, `lib/060-the-transition-plan.sh`, `lib/160-with.sh`, `bin/git-locks`, `crates/git-locks-core/src/bin/git-locks-preview/with.rs`, `crates/git-locks-core/src/git.rs`, `crates/git-locks-core/src/git/bounded_tests.rs`, `crates/git-locks-core/src/unix/pipe.rs`, `crates/git-locks-core/src/lib.rs`, `crates/git-locks-core/src/read.rs`, `crates/git-locks-core/src/publish.rs`, the pull request body, review threads, and the prior case papers.

Review basis: DELTA_ANCESTOR. `86fd04f446354b5bf7619bdf4c754b66b6dbb274` is the parent of the sealed head. `git diff 86fd04f446354b5bf7619bdf4c754b66b6dbb274..9f61148729a9e44787de4711cbd2270f1c01ea6c` changes one line in `crates/git-locks-core/src/git.rs`.

Not executed in this case: clock suite, wrapper suites, Rust preview, bounded Git probes, and a forced `io::pipe()` failure. Triage uses source inspection. CI, hosted-fast, and earlier receipts are REPORTED observations of merge-gate state.

Coverage limit: files unchanged by the delta were rechecked only where prior findings, touched contracts, callers, or acceptance claims required it. A full re-review of the pull request against `origin/main` was not repeated.

## Claims

H-C-1: Bash verification and cleanup snapshot reads run under the 10-second Git budget.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `with_verify` and `with_cleanup` still call `GIT_ADMISSION_BUDGET=1 snapshot`. The delta does not change those files. Budgeted snapshot reads still use `capture_text_at`. Budgeted `snapshot_batch` still stages object IDs before `g cat-file --batch`. Budgeted `hash_paths` still writes names to a file, then captures `hash-object --no-filters --stdin-paths`.

H-C-2: A verification timeout is reported as `store-read` naming the budget, with `with-failed` reason `verification` and exit 125, and the command does not launch.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: `admission_git_within_budget` writes the budget diagnostic and returns 2. `cmd_with` still maps a verification status other than 1 to `with-failed verification` and status 125, and launches only after verification returns 0. The delta does not change this mapping.

H-C-3: A cleanup timeout is reported as `store-read` naming the budget, with `with-failed` reason `cleanup` and exit 125.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE. Runtime was not executed here.
Evidence: cleanup snapshot failure is still captured by `cmd_with`, which emits `with-failed cleanup` when the status is neither 0 nor 125, and sets status 125.

H-C-4: Bash staging and capture keep inherited descriptors from holding the budgeted caller on a pipe.
Assessment: SUPPORTED as source correspondence for the Bash paths. Basis: SOURCE.
Evidence: budgeted metadata reads still capture Git output on a regular file. Batch input and hash names are still fully written before Git starts.

H-C-5: The Rust preview uses one budgeted source for admission, reverification, renewal, and release.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: `budgeted` still clones the store with `with_read_budget(GIT_BUDGET, monotonic)`. `source` is `Traced::new(&budgeted_store, environment)`. `admit`, `reverify`, `run_owned` renewal, and `release` use that source. `GIT_BUDGET` is 10 seconds. Batch reads use `run_with_input(["cat-file","--batch"], input)`. Path hashing uses `run_with_input(["hash-object","--no-filters","--stdin-paths"], list)`.

H-C-6: Bounded Rust Git I/O returns at the deadline when a writer remains on stdout or stderr.
Assessment: SUPPORTED as source correspondence for the output workers. Basis: SOURCE.
Evidence: bounded runs still create a cancellation pipe. Output workers wait in `pipe_ready` for `POLLIN` or cancellation. At the deadline the runner drops `cancel_writer`, waits for the child, and joins the workers.

H-C-7: Bounded Rust stdin writes cannot outlive the deadline when a reader remains open.
Assessment: REFUTED as a general guarantee. Basis: SOURCE, INFERENCE.
Evidence: `write_pipe` still waits in `pipe_ready` for `POLLOUT`, then calls blocking `stdin.write` of up to 512 bytes. The crate still does not set the child stdin pipe nonblocking. Cancellation wakes `poll`. It does not interrupt a blocked `write`. After the deadline, the runner joins the writer. The delta does not change `write_pipe`.

H-C-8: The sealed head merges cleanly with `origin/main` and keeps the budget behavior.
Assessment: SUPPORTED. Basis: SOURCE, EXECUTED identity checks.
Evidence: `git merge-tree --write-tree origin/main HEAD` produced tree `0dcbf4dca413268c82d057c1613aa6090cec328c`, which matches the sealed head tree. The delta does not change Bash budget files.

H-C-9: The committed `bin/git-locks` matches the assembled library sources.
Assessment: SUPPORTED. Basis: EXECUTED assembly into the case store, compared with the committed file.
Evidence: assembly output sha256 `89a16742bea19fb43f329ee6ef4d21bb7a48d5bbe79f4f160c0465c4c3d52966` matches `bin/git-locks`.

H-C-10: A cancellation-pipe setup failure before Git starts is reported as `Bounded::Spawn`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: on Unix, when a bound is present, `run_bounded` creates the cancellation pipe with `io::pipe().map_err(Bounded::Spawn)?` before `command.spawn()`. `Bounded::Spawn` means Git could not be started and did nothing. `capture_output` already maps `io::pipe()` and `try_clone` failures to `Bounded::Spawn`. The previous mapping was `Bounded::Io`, which means Git started and talking to it failed.

H-C-11: Publication treats a pre-spawn cancellation-pipe failure as a known startup failure.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE, INFERENCE.
Evidence: `publish` maps `Bounded::Spawn` to `Publication::Failed("cannot run git update-ref: ...")`. It maps `Bounded::Io` to `Publication::Uncertain("lost contact with git update-ref: ...")`. `migrate` maps `Bounded::Spawn` to `Migration::Transaction` and `Bounded::Io` to `Migration::Uncertain`. A pipe failure before `command.spawn()` means the transaction did not start, so Failed or Transaction is the matching classification. `PublicationWatch` records uncertainty only for `Publication::Uncertain`.

H-C-12: Failures after Git starts remain `Bounded::Io` or `Bounded::Deadline`.
Assessment: SUPPORTED as source correspondence. Basis: SOURCE.
Evidence: missing pipes after spawn, wait errors, reader join errors, and stdin completion errors still map to `Bounded::Io`. A deadline kill still returns `Bounded::Deadline`. The delta changes only the pre-spawn cancellation-pipe mapping.

H-C-13: The prior HIGH finding F-1 is repaired at this head.
Assessment: REFUTED. Basis: SOURCE.
Evidence: `write_pipe` at lines 471-492 is unchanged from the prior head. The only delta hunk is the cancellation-pipe error mapping at line 269.

## Findings

H-F-1: A bounded Rust stdin write can block after `POLLOUT`, and deadline cancellation does not wake that write. If a reader remains open, joining the writer can keep verification or cleanup from returning within the Git budget.
Status: CONFIRMED by source and platform pipe rules. Basis: SOURCE, INFERENCE.
Severity: HIGH. A hang past the budget loses the essential timeout guarantee and can prevent guarded cleanup after a verification stall.
Origin: INTRODUCED. The mechanism remains present at the candidate.
Disposition candidate: REQUIRED_REPAIR.
Evidence: `crates/git-locks-core/src/git.rs` lines 327-336 and 471-492; `crates/git-locks-core/src/unix/pipe.rs` lines 6-8 and 9-41; `seal/pipe-rules.txt`. Linux `poll(2)` states that a write larger than the available space in a pipe still blocks unless `O_NONBLOCK` is set. Linux `pipe(7)` states that a blocking write of at most `PIPE_BUF` bytes may block if there is not room for those bytes immediately. The comment that limiting writes to `PIPE_BUF` avoids blocking after poll reports space does not match that rule.

H-F-2: The Unreleased changelog entry names only the Bash wrapper. The same change also applies the budget to Rust preview verification and cleanup reads.
Status: CONFIRMED. Severity: LOW. Disposition candidate: FOLLOW_UP.
Evidence: `CHANGELOG.md` line 7 is unchanged.

H-F-3: The pull request body cites verification for earlier heads, not `9f61148729a9e44787de4711cbd2270f1c01ea6c`.
Status: CONFIRMED. Severity: INFORMATIONAL. Disposition candidate: FOLLOW_UP.
Evidence: pull request body sha256 `ff9d65f079613fb1befa73f4d55077601ab044f6d490fb23c3760475d0d35cb1`.

The cancellation-pipe mapping change introduces no new confirmed defect in the inspected callers. No regression test covers the `io::pipe()` failure classification. That absence is not itself an adverse consequence while the mapping matches `capture_output` and the `Bounded` contract.

## Coverage limits

Suites, the Rust preview, and the stall fixtures were not executed. Sequential review was not blind. Fresh contexts were unavailable.

Stateful rows: polling and deadline behavior were inspected in source. Runtime outcome pairs were not exercised. Saved positive evidence is inapplicable to this budget change. Identity and readiness decisions were inspected at the budget flag, budgeted source, pipe readiness checks, and the Spawn versus Io classification. CLI recovery commands are inapplicable beyond the inspected error mapping. Repository conventions were inspected in source; host lint and suites were not run.

The fresh blind code pass was not performed. This delta is a material code revision reviewed by an investigator who saw earlier findings. A fresh context was unavailable.

Merge-gate observations, recorded as REPORTED state rather than as the Baker Street verdict: required `lint-and-test` for this head was still in progress; hosted-fast run `48945347158` was in progress; the Footprint comment still names head `86fd04f446354b5bf7619bdf4c754b66b6dbb274`; review thread for F-1 remains unresolved; CodeRabbit `CHANGES_REQUESTED` remains on the pull request; the CodeRabbit cancellation-pipe thread is resolved.
