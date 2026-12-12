# Isolated tests and benchmarks

Every test and benchmark runs in the Docker worker. The host needs Docker,
Python 3, and Git; Node and the test dependencies live in the toolchain image.

```sh
make test
make check-fast
make lint
python3 scripts/docker-run.py python3 test/capacity.py
python3 scripts/docker-run.py bash test/unicode-missing-locale.sh
make study-observation OBSERVATION_OUT=/work/artifacts/observation-red
```

`make lint` runs `make lint-container` in the worker: first `lint-python`, `ruff check --no-cache --quiet` with the ruff release the toolchain image pins (`scripts/docker/Dockerfile`, version and per-architecture SHA-256; `ruff.toml` requires the same version and excludes `scripts/vendor/`), then shellcheck, shfmt and `test/test-shards.py`. Without ruff on `PATH`, `lint-python` fails with a message naming ruff; it never skips and never falls back to the host. `test/test-shards.py` fails when `lint-python` is not exactly that guarded `ruff check` after the Docker guard, or when `lint-container` does not run it, and it runs the real target with only `bash` and `node` on `PATH` to show the missing-ruff failure.

`make test-docker` is an alias for `make test`. CI uses this same runner, including
the missing-locale regression. Direct test and benchmark entry points invoke
the pinned, vendored [docker-guard](../scripts/vendor/docker-guard/UPSTREAM.md)
through a local adapter. Setting `GIT_STUNTS_DOCKER=1` or `GITHUB_ACTIONS=true`
on the host does not bypass the adapter. Production `bin/git-locks` has no
Docker or Node dependency.

On a pull request whose changed files all lie under `crates/` or `docs/`, or are `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` or a top-level Markdown file, CI skips the `bash-compatibility`, `git-compatibility` and `unicode-without-en-us` jobs, which exercise only `bin/git-locks` and `lib/`. `lint-and-test` and `rust-core` always run, and a push to `main` runs every job.

## Test tiers

Validation runs as two tiers, both inside the guarded Docker worker.

- The complete tier is `make test` (`make test-container` in the worker): every suite of every `test-shard-N` target. CI runs it as the `suite` jobs, and the required check `lint-and-test` passes only when the Docker lint and every shard pass. It is the only merge gate.
- The fast tier is `make check-fast` (`make check-fast-container` in the worker). It runs the suites listed in the `Makefile`'s `FAST_TIER` through `scripts/test-tier.py`, which prints one `SKIP <suite> (complete tier only)` line for each complete-tier suite it omits, then one `PASS <suite> <seconds> s` or `FAIL <suite> <seconds> s` line per suite, then a total. It runs every listed suite even after a failure, and exits 1 if any failed. Its budget is 120 seconds of wall time on the reference runner, one `mac-node` slot (measured below). The ordinary CI workflow and git hooks omit the fast tier. The [on-request hosted workflow](../CONTRIBUTING.md#request-a-hosted-fast-tier-receipt) can produce the same receipt. Only the complete tier satisfies the merge gate.

The git hooks run on the host without Docker: `pre-commit` runs the host lint, and `pre-push` runs the host lint and the roadmap check, then prints one line naming `make check-fast` as the next step.

`make check-fast` runs on the host through `scripts/check-fast.py`. When the checkout is clean (no staged, unstaged or untracked nonignored change) and the tier passes, it writes the receipt `.test-results/check-fast/<commit>.json`, which names the tested commit, the `FAST_TIER` suites, the `test-tier` total line, the image, the source-archive hash, the Docker slot, the wall time and every `SKIP`, `PASS` and `FAIL` line. Run again for the same clean commit and the same suites, it reuses that receipt, prints its total line, and runs nothing. When the runner's own receipts do not show this fast-tier run, the command fails and writes no receipt. On a dirty checkout it still runs the tier but writes no receipt, since no commit holds what it tested, and a checkout that changes during the run gets none either. A run fails if Docker cannot start the worker or the worker is busy. If runner availability prevents a passing receipt from either the local or hosted path, report fast-tier verification as pending. `make push-verified` refuses a dirty checkout, runs `make check-fast` for the commit (or reuses its receipt), fails if the checkout changed during the run, then runs `git push $(PUSH_ARGS)`.

Before a pull request that changes code is marked ready, its head commit needs a passing fast-tier receipt; a work-in-progress push needs none. `CONTRIBUTING.md` and `AGENTS.md` state the rule. The complete tier in CI remains the merge gate.

`FAST_TIER` holds suites of the complete tier only, chosen to finish, with the worker's start-up, within 120 seconds of wall time on the reference runner. `test/test-shards.py`, run by `make lint-container`, fails when a `FAST_TIER` suite is not in the complete tier or is listed twice, when `check-fast-container` does not run exactly `FAST_TIER` through the runner, when `check-fast` or `push-verified` does not run `scripts/check-fast.py` and it does not use the guarded worker, when `scripts/hooks/` contains an unsupported file or statement, a script uses non-LF newlines or omits, repeats, or reorders a required host statement, or `pre-push` lacks exactly one final literal `echo` naming `make check-fast`, or when the ordinary `.github/workflows/ci.yml` workflow mentions the fast tier; with the shard checks below, a `test/*.py` or `test/*.sh` file in neither tier fails it too. It checks that a receipt is reused only for the clean commit it names, with the same suites, after a pass. It also fails when a `.py` or `.sh` file under `test/` or `scripts/` (outside `scripts/vendor/`) is executable without starting with `#!`, or starts with `#!` without being executable.

A new suite always goes into a shard. Add it to `FAST_TIER` as well only if the fast tier, measured again, stays within 120 seconds. Cargo format, lint and tests (git-stunts/locks#73) and the cross-implementation parity matrix (git-stunts/locks#153) join the complete tier as CI jobs that the merge requires, in the Rust toolchain container or the guarded runner with its one capped `CARGO_TARGET_DIR`; they never join the fast tier, and they never fall back to host tools.

## In-memory Rust parity semantics

The focused Rust tests exercise the existing planner, publication retry loop,
admission and cleanup functions, and process supervisor. The store keeps
immutable snapshots and blobs in memory, and scripted clocks and process
events supply the ordering. The tests run with ordinary Cargo validation and
spawn no Git subprocesses or real child commands. They use no wall-clock
waits.

```sh
~/git/devcontainers/bin/devrun locks . --commit HEAD -- \
  cargo test --locked --test commit --bin git-locks-preview -- parity_
```

| #173 schedule | In-memory check | Real adapter coverage retained under #173 |
| --- | --- | --- |
| `root-conflict` | The conflicting writer rereads and refuses. The competing snapshot remains unchanged. Running the same witness with the expected-root guard bypassed fails. | Git locks the root ref and refuses the stale expected OID. |
| `root-stale` | The disjoint writer retries against the competing root, preserving the winner's job and path entries. Both claims are present in the new root. | Git reads the refreshed tree and publishes it with the observed OID. |
| `cancel-admission` | An unacknowledged successful publication is uncertain. Cleanup can remove its job and slot using the original acquisition. | Delivery of TERM, cancellation during Git publication, and suppression of child launch. |
| `cancel-child` | Scripted INT and TERM yield the corresponding status; the supervisor forwards the signal and stops the remaining group. | Signal delivery to a real child group, receipt of its exit status, and wrapper cleanup. |
| `cancel-cleanup` | A stale cleanup retries, removes only its owned job and slot, advances the semaphore generation, and preserves unrelated authority. | Delivery of TERM while Git cleanup is in flight, final status and emitted release lines. |
| `stale-acquisition` | At expiry equality, extend refuses. After replacement, both guarded release and extend leave an empty plan and preserve the replacement. | A different invocation serializes a distinct acquisition and leaves exact refs and record objects intact when the old owner retries. |
| `family-child-wins` | On replan, replacing a parent with a live child returns the descendants refusal and preserves the winning family. | Git publishes the child and parent update together; a real guarded parent release cascades. |
| `family-replacement-wins` | On replan, the stale child sees the new holder and is refused without changing the winning root. | Git publishes the replacement and preserves the exact acquisition that the real CLI reports. |
| `semaphore-contention` | Capacity lost after the initial read causes an atomic refusal. Neither the path nor the other requested slot is granted. | Git rechecks the published capacity and the wrapper starts no child after refusal. |

The [guarded Linux qualification](#linux-cli-parity) covers the real adapter
column, including both executables and both Git versions. The dedicated
[#173 schedule runner](https://github.com/git-stunts/locks/pull/432)
adds 50 repetitions per case with `PARITY_SCHEDULES=1`. Native terminal
qualification is tracked separately in [#153](https://github.com/git-stunts/locks/issues/153).
The in-memory check establishes Rust semantics only.

## Linux CLI parity

Run the full parity validation with `make parity-linux` for the Git shipped
in the guarded worker, or `make parity-linux-floor` for Git 2.39.0. For the
floor, first run `python3 scripts/git-compatibility.py fetch --release 2.39.0`
on the host. The worker builds that pinned archive and runs with that Git
first on `PATH`. Set `PARITY_IMPL=bash` or `PARITY_IMPL=rust` to run one
executable. The default runs both within one worker's standard resource bound. The older releases in the Git compatibility
workflow are below the supported floor and exercise reference refusal.

The **Linux parity matrix** workflow builds the Rust preview from the exact
source commit in the pinned Rust container. Complete CI calls it for pull
requests and pushes to main. The job calls `linux-parity.yml` from the same
commit as its caller. External actions in both workflows remain pinned to full
release SHAs. Candidate staging dispatches require the suite to pass and the
parity job to be skipped, because staging verifies its own executable artifacts.
A separate manual run is available for fixture diagnosis. It passes the executable,
build receipt, and separate renewal result to one guarded job per Git and
implementation. Separate jobs give each executable the full worker time
budget and retain separate evidence directories in the same workflow run. For a
local worker run, use a clean tracked checkout and provide those files in
`parity-input/`. The runner checks the executable digest and the source
commit before running it. Name the renewal build log `renewal.txt` so it enters
the guarded source copy. Without those files the Bash cells run and the Rust cells
are recorded as `unrun`. A startup failure records its own result and log and
leaves untouched Rust fixture cells `unrun`.

Each local invocation retains a fresh directory under
`.test-results/artifacts/parity-worker/run-<id>/` or
`.test-results/artifacts/parity-floor/run-<id>/`. Hosted matrix artifacts
retain the report directly in the corresponding profile directory.
Each result directory contains `matrix.json`, one log per attempted cell, and
`receipt.json` for the [evidence verifier](../test/observation/verify-evidence.py).
Each row identifies a shared suite or one of its separately witnessed cases on
one executable and Git configuration. Case rows name the object format, root
condition, migration or invocation under test and link to its suite log. Cells record `passed`, `failed`, `deliberate-difference` with a
link to the register, or `unrun` with the reason. A suite failure takes
precedence over a registered difference. The report lists harness and
reference-only calibrations separately, and carries the Rust-only renewal
result outside the shared cells. The complete CI check requires successful
Linux parity for pull requests and main pushes. Staging dispatches verify
their candidate artifacts separately. The Linux report feeds the cross-platform
verdict (#153).

Set `PARITY_SCHEDULES=1` on either Linux parity target to add the deterministic
schedule section. Each selected executable runs 50 repeats of each event-gated
case, with a new fixture store on every invocation. The `schedules` section
records the expected repeat count and the outcome, exit status, and retained log
for every attempt. Each attempt must exit successfully and emit exactly one
matching result. The runner checkpoints each completed attempt before starting the next. A failed attempt stops that schedule and fails the run. A timeout stops all remaining schedules in the worker so container teardown can reap any surviving candidate. Use
the build receipt and the executable digests in the report to attribute every
repeat to the tested source and binary.

To retain hosted evidence, run the Linux parity workflow manually with
`gh workflow run linux-parity.yml --ref main -f schedules=true`. The workflow
uploads the per-profile reports and a separate `schedule-calibration`
artifact. The calibration compares the Bash reference with two disposable
executables and requires the affected schedules to fail when the expected
root comparison or the stale-owner release guard is removed.

### Fast tier measurement

The reference runner is one slot of the maintainer's `mac-node` Docker host (Apple silicon, 18 CPUs). Recorded 2026-12-04 from the maintainer workstation, with that daemon reached over SSH, through `scripts/docker-run.py` with `GIT_LOCKS_DOCKER_SLOT=1`. The worker had its standard limits, two CPUs and 2 GiB of memory including swap, and ran the toolchain image `sha256:e0afd87227692b22ba52532ffd07bb838e69af01a98477ecc61053c9fbdbcf84` built from this `scripts/docker/Dockerfile`. The fast tier (`scripts/docker-run.py make check-fast-container`) took 67.7 seconds of wall time from the host, of which the suites took 49.5 seconds and the worker's start-up, input copy and receipt export the rest. A second run on another slot took 50.8 seconds of suites. The fast tier runs these 28 suites, in this order:

| Suite | Seconds |
| --- | --- |
| `test/docker-boundary.py` | 1.3 |
| `test/docker-resources.py` | 0.4 |
| `test/docker-slots.py` | 0.0 |
| `test/acquisition-identity.py` | 4.2 |
| `test/state-coherence.py` | 1.4 |
| `test/root-refs.py` | 1.5 |
| `test/test-hooks.py` | 0.6 |
| `test/store-hooks.py` | 1.8 |
| `test/store-selection.py` | 1.7 |
| `test/store-home.py` | 4.0 |
| `test/planning-graph.py` | 0.8 |
| `test/doctor-findings.py` | 1.1 |
| `test/doctor-operational.py` | 0.8 |
| `test/renewal.py` | 0.8 |
| `test/sem-acquire-guards.py` | 1.2 |
| `test/evidence-verifier.py` | 1.5 |
| `test/nul-streams.py` | 3.9 |
| `test/help-synopses.py` | 0.2 |
| `test/build-help.py` | 0.1 |
| `test/git-floor-docs.py` | 0.0 |
| `test/sem-verb-options.py` | 3.0 |
| `test/unicode-locale.sh` | 0.2 |
| `test/unicode-locale-calibration.sh` | 0.3 |
| `test/root-cas-calibration.py` | 2.6 |
| `test/store-failures.py` | 4.1 |
| `test/store-bootstrap.py` | 3.1 |
| `test/store-environment.py` | 4.8 |
| `test/release-guards.py` | 3.9 |

The complete tier, timed suite by suite the same day in one worker (`scripts/test-tier.py` with every suite), took 346.5 seconds. The fast tier omits these 15 complete-tier suites, which took: `test/output-contract.py` 79.5, `test/test.sh` 71.8, `test/test-clock.py` 25.8, `test/store-recovery.py` 21.0, `test/wrapper-lifecycle.py` 19.8, `test/capacity.py` 13.1, `test/store-maintenance.py` 10.5, `test/store-integrity.py` 8.3, `test/input-contract.py` 8.3, `test/time-arithmetic.py` 7.7, `test/literal-paths.sh` 7.3, `test/directory-token-churn.sh` 7.3, `test/observation/study.py` 7.1, `test/utf8-json.py` 6.9 and `scripts/roadmap.py --check` 0.0 (the `pre-push` hook runs it on the host instead). Every other complete-tier suite is in the table above.

The earlier measurement ran the Bash CLI as one suite, `test/test.sh`. It took 72 to 80 seconds on its own and stayed outside the fast tier. The four themed Bash CLI suites now run separately in the complete tier. The smoke suite contains the quick usage and build checks. The claims, concurrency, and integrity suites also run when Linux parity invokes the same aggregate command, `bash test/test.sh`. The shard check requires the aggregate and the complete tier to run each of the same four suites exactly once.

## CI shards

`make test-container` is the union of four shard targets, `test-shard-1` to `test-shard-4`, named by `TEST_SHARDS` in the `Makefile`, and runs them in order, so `make test` still runs every suite serially. CI runs the Docker lint (`lint-container`) and each shard as a parallel `suite` job through `scripts/docker-run.py`, each uploading its receipts as `test-docker-receipts-<target>`. The required check `lint-and-test` needs those jobs, runs even when one of them failed or was cancelled, and passes only when every one succeeded. The `bash-interpreters` job builds Bash 4.3 and 4.4 from the pinned sources once, runs the focused Bash checks, and uploads both interpreters as the `bash-interpreters` artifact; the `bash-compatibility` job then runs the same shards through that Bash 4.4, one job per shard, each uploading `bash-compatibility-<shard>-receipts`. The `git-compatibility` floor, Git 2.39.0, runs the contract suite as the same shards too, one matrix entry per shard, each building Git and uploading `git-compatibility-2.39.0-<shard>-receipts`; the releases below the floor run only the inventory and upload `git-compatibility-<release>-inventory-receipts`.

The `bash-interpreters` artifact expires after one day. If it has expired,
choose **Re-run all jobs** in GitHub Actions to rebuild it before the
Bash compatibility shards run. **Re-run failed jobs** can reuse the artifact
only while it remains available.

Run one shard locally with `python3 scripts/docker-run.py make test-shard-2`.

The shards are balanced by suite durations from a CI run, noted beside each target; `test/test.sh` alone sets the floor of about three minutes. To rebalance, read the per-suite start times from a `lint-and-test` job log (`gh api repos/git-stunts/locks/actions/jobs/<id>/logs --allow-escape-sequences`), then move recipe lines between shard targets. To add a shard, add its target to `TEST_SHARDS`, to the `suite` and `bash-compatibility` `matrix` lists, and as a floor entry of the `git-compatibility` matrix in `.github/workflows/ci.yml`. `test/test-shards.py`, run by `make lint-container`, fails when a suite file runs more than once, in one shard or several and with the same or different arguments, when a recipe line is not `python3 <file>` or `bash <file>`, when a top-level `test/*.py` or `test/*.sh` file is in no shard and is not listed as running elsewhere, when a file listed as running elsewhere no longer exists, when `test-container` is not the union of the shards, when the workflow does not run every shard in the `suite`, `bash-compatibility` and floor `git-compatibility` jobs, when a `bash-compatibility` shard builds its own interpreters instead of reusing the `bash-interpreters` job's, or when the `lint-and-test` step script differs in any way from the one that requires every needed result to be `success`; its negative cases mutate copies of the `Makefile`, the workflow and the test directory. A new suite goes into a shard; a new helper or a suite that runs elsewhere goes into its `ELSEWHERE` list with where it runs.

## Candidate executable

`LOCKS_TEST_CANDIDATE=<path>` makes `test/test.sh` (with `test/family-replacement.sh`) and every Python suite that runs the CLI drive that executable instead of `bin/git-locks` ([#68](https://github.com/git-stunts/locks/issues/68)); `test/candidate.py` holds the one switch, and `test/test.sh` puts the candidate on `PATH` as `git-locks`. A relative path is resolved against the current directory, and a value that is not an executable file stops the suite at once, so a typo never falls back to `bin/git-locks`. Unset or empty, every suite drives `bin/git-locks` exactly as before. Checks of the Bash script's own text, such as its generated header in `test/help-synopses.py` and the build comparison in `test/test.sh`, keep reading `bin/git-locks`, and so do `test/cooperating-workers.py`, which tests the shipped example whose `demo.sh` runs `bin/git-locks` itself, and the Bash-specific `test/bash-compatibility.py`, `test/bash-floor-suite.py` and `test/root-cas-calibration.py`.

With a candidate, `test/input-contract.py` requires the contract outcome of every fixture, because the register rows describe the Bash reference only; fixture setup still runs `bin/git-locks`. A success fixture may instead get the Rust preview's `not available in this preview` usage error, with no store effect, while that command's port is pending; the run lists those fixtures. Every refused fixture without setup also runs with no `GIT_LOCKS_STORE` and a `GIT_LOCKS_HOME` that does not exist, which must still not exist afterwards. [Development](development.md#rust-preview-binary) shows how to build the preview for the Docker worker. Other suites expect a complete implementation and fail on commands the preview does not run yet; the same section shows a router candidate that runs the ported commands (`claim`, `batch`, every `sem` verb including a waiting `sem acquire`, `extend`, `release`, `sweep`, `doctor` and `with`) in the preview and every other command in `bin/git-locks`.

## Test controls

Tests that use a fixed clock, pause gates, or tracing must set
`GIT_LOCKS_TEST_HOOKS=1` in their fixture environment. Use an isolated, disposable
store. Never enable these controls on a shared production store.

| Control | Effect in test mode |
| --- | --- |
| `GIT_LOCKS_NOW` | Sets lease time to a decimal Unix epoch; does not change wait time |
| `GIT_LOCKS_CLOCK` | Names a file holding a decimal Unix epoch that the test moves; lease time and wait time both read it; excludes `GIT_LOCKS_NOW` |
| `GIT_LOCKS_PAUSE_AFTER_READ` | Writes `<value>.ready` (one line when it is a FIFO), then waits for `<value>` to exist: with no cap after a FIFO line, otherwise up to 30 seconds |
| `GIT_LOCKS_PAUSE_BEFORE_COMMIT` | Uses the same gate before each publication attempt |
| `GIT_LOCKS_TRACE` | Appends snapshot and record-parse events to a file |
| `GIT_LOCKS_DOCTOR_APPEND` | Names a file whose lines `recover` reads after doctor's own output when it classifies a store, so a test can show that an unreadable finding, or a finding no repair addresses, is refused |

Without the literal opt-in value `1`, any supplied control, including an empty
value, returns a structured `usage` error and exit 2. This check runs before store
discovery, initialization, trace or gate writes, and wrapped-command launch.
Static help, version, and schema output remain available.

This opt-in prevents accidental use of inherited test settings. It does not
authenticate callers: a caller that controls the environment can also enable
test mode. The opt-in check does not remove test settings from a wrapped
command's environment.
`test/test-hooks.py` checks refusal before side effects, live reservation
preservation, explicit clock and gate operation, and normal wrapper cleanup.

### Tests do not use wall clocks

Tests use `GIT_LOCKS_NOW` or `GIT_LOCKS_CLOCK` for time and wait for readiness, a clock announcement, or process exit. The static check in `make lint` and the host pre-commit hook covers test sources, including comments and embedded scripts. Observation studies under `test/observation/` are outside the policy because they measure real time. In `test/test.sh`, each background command that pauses at a gate or waits on its clock uses `open_events`, `spawn` and `finish_bg`. One FIFO per case carries the command's announcements and exit, so an early exit fails the case.

The Docker runner has one 1800-second workload watchdog. CI's outer suite job has a 35-minute limit, which covers setup and evidence collection too. Both limits catch hangs. Test cases assert on events and state.

The store-failure suite checks the same publication attempts, candidate
identity, and store state for Bash and Rust. For Bash it observes the
external `sleep` calls through a subprocess shim. For a Rust candidate,
run the suite with `--retry-clock in-process`. This mode checks that the
shim sees no calls. The injected clock in `crates/git-locks-core/tests/publish.rs`
checks the exact 20 ms delay, once for a transient lock and five times for
a persistent lock. See git-stunts/locks#350 and the input contract in
git-stunts/locks#169.

`test/time-arithmetic.py` uses the same clock file with Bash and the direct Rust preview. The wait cases read `<clock>.ready` before replacing the clock file. They exercise decimal deadlines, zero wait, a backwards step, and a missing clock during an atomic path and semaphore wait. The publication-retry cases advance the file while a commit gate is held, then check the new lease time or overflow refusal. A malformed or absent file at startup is a usage error. A clock that fails during a wait is a clock error.

With `GIT_LOCKS_CLOCK=<file>`, every time read uses the file's value, and every wait for time to pass (the `with --wait` and `sem acquire --wait` retry interval and deadline) waits for the file to reach the next instant instead of for real seconds. Before each such wait the CLI writes that instant, one decimal line, to `<file>.ready` if the test created it as a FIFO; the write blocks until the test reads it. The test then rewrites the clock file; replace it by rename so the CLI never reads a partial write. Moving the clock past several intervals at once allows one retry, not one per interval. A clock moved backwards during a wait is a `clock` error (`test clock moved backwards while waiting`), exit 2, raised before the next attempt, so nothing is admitted at the earlier time. The file must be a readable regular file holding one decimal epoch, optionally followed by one newline, and no NUL byte; otherwise the command exits 2 before store discovery (or with a `clock` error if the file changes during a wait). Both refusals exit 2 but differ in reason: a bad clock file found at startup is a `usage` error, and one found while waiting is a `clock` error. Setting both `GIT_LOCKS_CLOCK` and `GIT_LOCKS_NOW` is a `usage` error. Give each concurrent waiter its own clock file and FIFO: announcements from several waiters on one `<file>.ready` arrive merged in a single read.

A pause gate writes `ready` and a newline to `<value>.ready` on every pass when the test created that path as a FIFO; the write blocks until the test reads it, so a test blocks on the read instead of polling for a file. The gate writes its line on every pass, before it checks for its release, so creating the gate file does not stop later passes from blocking: read once for every pass the command makes. A `with` makes more passes than its admission: under `GIT_LOCKS_PAUSE_AFTER_READ` its verification and cleanup read the store again, and under `GIT_LOCKS_PAUSE_BEFORE_COMMIT` its cleanup publishes again. Read from a thread that also watches for the process's exit, as `Run.ready` in `test/test-clock.py` does, so an unexpected exit fails the case instead of blocking it. A gate the test never reads keeps the command paused, and after the readiness line a FIFO gate waits for its release with no real-time cap; the runner's 1800-second workload limit (`scripts/docker-exec.py`, which applies to `make test` and to CI), not a test deadline, ends such a run. Without a FIFO, the gate creates a regular marker file as before and gives up waiting for its release after 30 seconds.

With `GIT_LOCKS_CLOCK` set, a waiter that has announced its instant re-reads the clock file every 10 ms; the test, not that interval, decides when time passes. Once the test has read the announcement, an INT or TERM to a `with` ends the wait with exit 130 or 143 and nothing published. A `with` still blocked writing its announcement to a FIFO the test has not read handles the signal only after that read. `sem acquire --wait` installs no signal handler: INT or TERM ends it by the signal's default action (a shell reports 130 or 143), and because it holds nothing between attempts, nothing is published; its temporary error file can remain in `TMPDIR`.

### Real-time pauses that remain in the product

Each of these pauses measures no time a test observes: it is bounded by an attempt count, by another process's progress, or by a command's exit. None changes with `GIT_LOCKS_CLOCK`, except that the publication budget is then counted on the test clock.

| Pause | Where | Bound | Why it stays real time |
| --- | --- | --- | --- |
| 10 ms backoff after a lost compare-and-swap | claim (`lib/090-claim-planning.sh`), release (`lib/110-release.sh`), extend (`lib/140-extend.sh`), sweep (`lib/150-sweep.sh`), semaphore acquire, release, create and delete (`lib/170-semaphores.sh`), wrapper admission and cleanup (`lib/160-with.sh`) | `RETRIES` (200) attempts | A yield between replans; putting it on the test clock would stall every contended test until it moved the clock |
| 20 ms retry while another publisher holds the state ref's `.lock` | `transact` (`lib/060-the-transition-plan.sh`) | 6 attempts, then a store error | Waits for a concurrent Git publication, not for time |
| Timed reads of the publication completion pipe, up to 10 ms each and 1,000 polls (10 seconds) without `GIT_LOCKS_CLOCK` | `publish_within_budget` (`lib/060-the-transition-plan.sh`), for `with` and `sem acquire` | Git's exit, or the Git budget | EOF wakes the wrapper so it can recheck Git immediately. A child that stays live after EOF still has its budget checked. Under `GIT_LOCKS_CLOCK`, a test ends a stalled call by moving the clock |
| Up to 100 × 10 ms (one second) for a terminated publication to exit before `KILL` | `publish_within_budget` | Git's exit | A grace period after TERM so Git can remove its own ref lock |
| 10 ms polls for the supervisor's `pid` file, the command shell's `run` file, and the supervisor's `continue` file after a resume | wrapper start-up and job control (`lib/160-with.sh`) | The supervisor's exit, or the wrapper creating the file | Synchronizes processes inside the wrapper |
| Up to 100 × 20 ms (two seconds) for a signalled command's group to exit before `KILL` | `with_stop_child` (`lib/160-with.sh`) | The group's exit | A grace period after a signal; cases observe the exit status, not the grace |
| 50 ms polls for a gate's release, capped at 30 seconds without a FIFO | `test_gate` (`lib/050-the-snapshot.sh`) | The test creating the gate file | Test hooks only; uncapped in FIFO mode |
| 10 ms polls of the clock file | `clock_pause` (`lib/030-time-refs-records.sh`) | The test moving the clock, or a signal | Test hooks only; reads the fake clock |
| One second between `--wait` attempts without `GIT_LOCKS_CLOCK` | `clock_pause` | The `--wait` deadline | Production behavior, unchanged |

`test/test-clock.py` covers the clock, the FIFO gates and their missing cap (with a counting `sleep` on `PATH`, not a wall clock), signals during a clock wait, and the refusals.

## Worker isolation and limits

The runner copies current tracked files and nonignored new files, including
uncommitted changes. It excludes Git metadata and generated output and refuses
symlinks. It does not mount the host checkout, host home, Docker socket, caches,
or volumes. Inside the container it creates a new Git repository and one commit
from those copied files. This is a fixture for tests that inspect committed
evidence; it contains no source-repository history, remotes, alternates,
credentials, hooks, or linked worktrees. Its commit ID identifies the isolated
input, not a commit from the source repository.

The worker uses `--network none`, a read-only root filesystem, an unprivileged
user, dropped capabilities, and `no-new-privileges`. Only image construction
downloads toolchain packages. The image contains no source or test output.
The adapter also checks container evidence, the approved source location,
tmpfs mount boundaries, and absence of network interfaces other than loopback.
It is a guard against accidental raw execution, not a sandbox against a user
who controls Docker or edits the guard.

One stable image (`git-locks-tests:local`) is shared, and by default one worker (`git-locks-tests`) is reused. An OS lock in the caller's temporary directory serializes runs of a worker across checkouts, so callers that share a daemon must also share `TMPDIR` for it to serialize them. An already-running worker is never restarted automatically.

A Docker daemon with room for several workers can run them side by side. Set `GIT_LOCKS_DOCKER_SLOT` to one digit from 1 to 9, and the run uses the worker `git-locks-tests-<slot>` and the lock file `git-locks-docker-tests-<slot>.lock`, so runs in different slots never wait for each other's lock or touch each other's container. Any other value exits 2 before Docker is contacted. Each slot keeps the resource limits below, so size the number of slots to the daemon's CPUs and memory. Slots still share two things. They share the image tag: each run pins the image by ID once it has checked or built it, creates its worker from that ID, and refuses if another run rebuilt the tag from a different recipe in between. And they share a checkout's `.test-results`: a checkout holds one Docker run at a time whatever its slot, and a second run in the same checkout exits 2, so receipts and the evidence budget below stay per checkout. Run slots from separate checkouts or worktrees. Each run stops the worker after
exporting receipts, which clears its temporary filesystems. Source changes
do not rebuild the toolchain image.

Resource limits are two CPUs, 2 GiB memory including swap, 256 processes,
512 MiB each for `/work` and `/tmp`, 32 MiB for the container home, and a separate
16 MiB tmpfs for live logs and exported evidence. Private `/dev/shm` is also
explicitly capped at 16 MiB and monitored; daemon-wide defaults cannot enlarge it.
`TMPDIR` is explicitly `/tmp`.
The runner checks host and Docker VM backing-filesystem free space before work
and monitors both during execution, stopping below 50 GiB. The smaller quota
filesystems have their own limits and a 1 MiB remaining-space stop threshold. Inputs are limited to
64 MiB; individual generated files and the test log are capped at 16 MiB.
Each invocation has a 30-minute timeout. On completion, timeout, or any monitor
failure, the runner kills every process created after its container baseline,
including descendants in other sessions and groups. Container teardown is the
final boundary if process inspection or termination itself fails.
The project uses no compiler cache
or data volumes; the toolchain image and its build cache must remain within
the shared 20 GiB project budget.

`.test-results/isolation.json` records the image, copied-input archive hash,
command, and Docker configuration. `latest.log` and `result.json` record the
latest command. Write evidence that must survive teardown under
`/work/artifacts/<unique-name>`; it is exported into
`.test-results/artifacts/<unique-name>`. Existing evidence is never overwritten,
and aggregate retained evidence is limited to 80 MiB, counting allocated blocks.
A new run reserves 16 MiB of export space before it starts. The live log/evidence
filesystem, latest host log, 1 MiB receipt-metadata reserve, and bounded Docker log leave the combined log
budget below 128 MiB. A monitored conservative count also includes generated
fixture files outside Git object storage; copied inputs are excluded. The
runtime data filesystems plus host receipts total less than 1.2 GiB, below the
4 GiB project data budget. `resources.json` records sampled peaks, minimum VM
free space, output bytes, and any resource refusal. Other container files
are disposable. Exported receipts are ignored by Git and never copied back
into a later test input.

The ordinary suite checks Docker isolation, raw-entry refusal, the state-root
protocol, existing behavior, and the complete observation study. The study
retains its original per-ref counterexamples as historical evidence and checks
all before/after root observations for the current protocol. Passing these gates
establishes their stated coverage, not the absence of other correctness defects.

## Retained evidence

`test/observation/verify-evidence.py` checks the retained targets in its
`TARGETS` list against their manifests. It reads the copied working tree,
including staged and uncommitted evidence. For both manifests and listed files,
the verifier opens each path component without following symlinks and reads
from the same regular file descriptor it inspected. A target fails when a listed file is
missing, is unreadable, is non-regular, or has different bytes. An unlisted entry,
an empty or unreadable subdirectory, or a listed path that is non-normalized or
outside the target also fails verification. Flat manifest digests are lowercase
SHA-1 (40 hex) or SHA-256 (64 hex). `make test` prints one
`Verified <n> paths in <target>` line per target. Use `--pair MANIFEST TARGET`
to check one pair and `--json` for a machine-readable report. A new evidence
directory needs its manifest and an entry in `TARGETS`.

Regenerate a flat manifest only when intentionally changing its retained
evidence. Review the exported files against the run, copy in the intended files,
then update the digest for each changed entry. Keys are paths relative to the
target directory, or the basename for a single-file target. Review additions and
removals individually.

For example, run the cooperating-workers recorder in the guarded worker, using
a fresh export name for each run.

```sh
python3 scripts/docker-run.py python3 test/cooperating-workers.py \
  --record /work/artifacts/cooperating-workers-refresh.json
```

After reviewing the exported file and deciding to replace the checked-in record,
copy it and regenerate its SHA-256 manifest from the repository root.

```sh
cp .test-results/artifacts/cooperating-workers-refresh.json \
  examples/cooperating-workers/recorded-run.json
python3 - <<'PYTHON'
import hashlib
import json
from pathlib import Path

target = Path('examples/cooperating-workers/recorded-run.json')
entries = {target.name: hashlib.sha256(target.read_bytes()).hexdigest()}
target.with_suffix('.sha256.json').write_text(json.dumps(entries, indent=2) + '\n')
PYTHON
python3 scripts/docker-run.py python3 test/observation/verify-evidence.py \
  --pair examples/cooperating-workers/recorded-run.sha256.json \
  examples/cooperating-workers/recorded-run.json
```

Commit the record and manifest together. The hierarchical-intentions archive
retains the exact source bytes and original digests for its historical run.

New runs write an evidence receipt in the shared format of `schema/evidence-receipt.schema.json`, for Bash-reference, Rust-candidate and differential runs alike. A receipt binds the source revision with a retained source archive or retained source copies, the scripts and tool versions, the fixture seed, the command, the environment and every exported artifact; its paths are relative to the target directory it is verified against. The verifier recognizes a receipt by the exact `schema` value `git-locks-evidence-receipt/1`, validates it against the schema and hashes the source archive and every source copy, script and artifact it lists, so listed source bytes are checked against their recorded digests. `source.revision`, the tool versions, the fixture seed, the command and the environment are recorded metadata: the verifier checks their format, not that the revision corresponds to the retained bytes. Its report states integrity (`pass` or `fail`) separately from coverage and review, which a hash check cannot establish and which it always reports as `not evaluated`.

Each evidence README labels what is **historical, as recorded** (the retained run, never re-executed) apart from what is **current validation** (what `make test` checks today). `test/evidence-verifier.py` holds the verifier's own negative tests.
