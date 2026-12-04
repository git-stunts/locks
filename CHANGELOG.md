# Changelog

All notable changes to this project are recorded here. The format follows Keep a Changelog; versions follow SemVer.

## [Unreleased]

- Pull requests that change only the Rust crate or documentation skip the Bash, Git and locale compatibility CI jobs; `lint-and-test` and `rust-core` always run, and `main` runs every job. The `git-compatibility` job no longer runs the full contract suite on Git 2.38.5, below the floor, where a store-reading line hung until the 30-minute guard ended it on every run and kept `main` red; the release is still built and must refuse every store scenario for the missing `--no-recurse`. `CHANGELOG.md` merges with Git's `union` driver (`.gitattributes`).
- Cancel a pull request's superseded CI run when a new commit is pushed, so stale heads stop holding the runners the current head needs. Runs on `main` are never cancelled.

- Remove every wall clock from `test/test.sh`, `test/store-failures.py`, `test/time-arithmetic.py` and `test/test-hooks.py` (#179): no sleep, deadline loop, `timeout=` bound, elapsed-time assertion or wall-clock read remains. `with --wait` and `sem acquire --wait` cases wait on their own `GIT_LOCKS_CLOCK` file and move it after reading the CLI's announcement; gated interleavings read the gate's FIFO readiness line; the abandoned root lock asserts exactly six publication attempts separated by five 20 ms pauses, which a fake `sleep` on `PATH` logs, instead of a two-second bound, and the transient one holds the first failed attempt at a FIFO in the Git shim until the test removes the lock, then asserts exactly two. `test/test-hooks.py` uses a fixed far-future epoch instead of `time.time()`, and proves a gate waits for its release by its first poll through a fake `sleep`. The `timeout=` hang guards in these four files go now rather than with git-stunts/locks#182, because the owner's no-wall-clock rule forbids them; a hang is ended by the Docker worker's 1800-second workload limit. A command that exits before its expected announcement fails the case instead of waiting. The `list` timing line in `test/test.sh` is gone.

- Tighten `test/git-compatibility.py`: below the Git floor, each scenario must fail on the store read with the `--no-recurse` refusal; a fixture or validation error no longer counts as evidence of the floor.

### Added

- Add the non-default Rust preview binary `git-locks-preview`, a binary target of `crates/git-locks-core` that `make install` does not install (#68). One parser covers every synopsis of `docs/contract.md`: each argument error of a known command is one `{"event":"error","reason":"usage","detail":...}` line on stderr naming the offending option, placeholder or value, nothing on stdout, exit 2, checked before any store is discovered, created or read, including the clock-relative `--ttl` and `--wait` limits and `batch` records on stdin. `help`, `--help`, `-h`, `<command> --help` (including `version` and `schema`), `version` and `schema` print what the Bash reference prints, read from the built `bin/git-locks`; every other command checks the test controls, the test clocks and the default store's `HOME` as the reference does, then refuses with a stable "not available in this preview" usage error until its port merges. `LOCKS_TEST_CANDIDATE=<path>` makes `test/test.sh` and every Python suite that runs the CLI, except the shipped cooperating-workers example, drive that executable; unset, they drive `bin/git-locks` as before. `test/input-contract.py` then requires each fixture's contract outcome, and the preview meets it for every refused fixture of the catalogue. `bin/git-locks` and its output are unchanged.
- Record the reservation lifecycle contract (#138) in `docs/decisions/reservation-lifecycle.md`. Manual renewal stays the default and nothing changes for `with` without the new flag. An opt-in `with --renew` mode, for the Rust preview (#78), renews every acquisition of the invocation in one guarded publication when a third of the TTL has elapsed, never shortens a lease, and on loss or failed renewal stops the command's process group (TERM, 2 seconds' grace, KILL), releases what it still owns, reports `lost` or `with-failed` with the new reason `renewal`, and exits 125; the Bash reference has no renewal mode. Lease time stays on the wall clock for interoperability; Rust deadlines use monotonic elapsed time; the Bash wait stays on the wall clock. One admission deadline bounds every replan, sleep and Git call after the first pass, every Git call gets a 10-second budget, and `--wait 0` keeps its meaning of one pass that may replan after a lost root comparison (#151 implements the Bash side). The record also states uncertain-publication, cancellation and cleanup rules, that stopping and renewal cannot fence a paused writer, and one outcome for each of ten schedules. `docs/time.md` and `docs/wrapper-lifetime.md` link it and state where the Bash reference does not yet meet it.
- Add a non-default Rust core crate, `crates/git-locks-core`, that is not installed and that nothing calls (#134). It reads the entries and blob bytes of one `refs/locks/state` root through Git CLI plumbing run with the isolation of the Bash reference's `store_git`: inherited `GIT_*` variables removed except `GIT_LOCKS_*`, no system or global configuration, no replace objects, no lazy fetch, no prompts, hooks and fsmonitor off, and `LC_ALL=C`. It accepts a loose or packed direct root, returns an empty snapshot for a store with no root, and refuses a symbolic, dangling or cyclic root, a broken root ref, legacy per-entry refs, a non-tree root, every entry the Bash `snapshot` refuses (a mode other than `100644`, a non-blob, an invalid or duplicate name, a record containing a NUL byte), a missing or corrupt object and truncated or malformed `cat-file --batch` output with typed errors that all map to `store-read`. The repository gains a Cargo workspace, `rust-toolchain.toml` pinned to Rust 1.96.0, a committed `Cargo.lock` with no dependencies, the Makefile targets `rust-test`, `rust-dev` and `rust-container`, and a `rust-core` CI job in the pinned `rust` base image of `flyingrobots/rust-dev:1.96.0`. `docs/development.md` says how to run them in the shared flyingrobots guarded runner and where build output goes. `bin/git-locks`, `lib/`, the store format and the Bash test suite do not change.
- The Rust core crate decodes a state root into typed lock, semaphore-metadata and slot records that keep their stored bytes and object ID beside the checked values, and models a transition plan with `plan_set`'s contradiction rules and a named redirect for re-claims (#73). It refuses every record and entry the Bash reference's `validate_record` and per-entry `validate_snapshot` checks refuse, with the same `store-read` detail; a shared rejection table runs through both. Nothing calls it; `bin/git-locks` and `lib/` do not change.
- The Rust core crate defines each reservation invariant once, in `src/predicates.rs`: liveness (`expires > now`; equality is expired), path coverage, family admissibility and semaphore room (#72). One evaluation checks the relations between a root's records as `validate_relations` does, in a mutation mode that stops at the first violation with the Bash `store-read` detail and a diagnosis mode that returns every violation with its `doctor` code; a child of an expired parent is the one diagnosis-only finding. A shared relationship table runs through both modes and through the Bash `list` and `doctor` in both hash formats, and a crate test fails if a statement outside the predicates module compares or subtracts a value it names `expires` (a renamed variable is out of its reach). The Bash `doctor` disagreement found on roots with a bare `sem/meta` or `sem/gen` entry is filed as #213. Nothing calls it; `bin/git-locks` and `lib/` do not change.
- The Rust core crate publishes a successor state root through the Git CLI only while `refs/locks/state` holds the expected root (#137): blobs with `hash-object -w`, the successor tree in a private index, and `create` or `update <new> <old>` in one `update-ref --no-deref --stdin` transaction, as the Bash `transact` does. Results are published, root mismatch, ref lock busy after a jittered retry of the same candidate, `store-write` failure, or uncertain when `update-ref` is killed at an optional caller deadline or contact with it is lost after it started. A retry policy with jittered exponential backoff is exported for later replan loops. Tests only; nothing calls it.
- The Rust core crate plans `claim` and `batch` against one decoded root as pure functions that return a transition plan and one decision per claim, without printing, exiting or running Git (#71). Each refusal the Bash `plan_claim` and `plan_family` print (a path held directly or via a prefix, `duplicate` within a plan or via another record of the batch, and `parent` with `cycle`, `descendants`, `holder`, `missing` or `expired`) is a decision whose fields match the Bash line, checked against `bin/git-locks` on shared fixtures. Tests only; nothing calls it.

- Record the public input contract (#169) in `docs/contract.md`, linked from `docs/usage.md` and the README. It states the command synopses; the grammar of job, parent and semaphore names (the current pattern, no length limit, case-distinct, and `a..b`, `a.lock` and `a.` valid because names are state-tree entries, not refs); `--sem NAME[*COUNT]`, repeatable for distinct names, with COUNT from 1 through 4,294,967,295 and leading zeros read as decimal; how option values that begin with `-` are read; the diagnostics the contract requires (one error line per argument error, before any store is touched; explicit help; the whole usage object only for a missing or unknown command), which the Rust preview implements (#68); a version and upgrade policy for the whole public contract; and a register of the Bash reference's deliberate differences, D1 to D6. The Bash reference's diagnostics do not change: where they differ from the contract, a register row says so. `test/input-contract.py`, run by `make test`, runs the fixtures of `test/input-contract.json` against `bin/git-locks` and fails on a departure no register row permits or on a register row that no longer describes one. Filed #193 for `show` and `ttl` accepting `--ttl`.

- Record the offline recovery contract for damaged lock stores in `docs/decisions/offline-recovery.md` (#61). Each damage class is either repaired or refused: an expired malformed record, including one written by 0.3.0 or earlier without `acquisition`, path-index inconsistencies that need no choice between owners, and stale Git lock files can be repaired; missing objects, a root alongside legacy refs, ambiguous ownership and every other finding are refused. Any repair requires stopped clients and a verified byte-preserving backup with a receipt. The record also defines a checked restore, lists what rollback cannot promise, and gives the fixture table that #142's procedure must pass. `docs/state-integrity.md` and the upgrade section of `docs/state-protocol.md` link to it; the upgrade section now says how to remove pre-0.3.1 records before migration. Documentation and one source comment only: no repair command exists yet, and every command still refuses a damaged store.
- Record the lock store's storage lifecycle contract in `docs/decisions/storage-lifecycle.md`: retention, pruning maintenance only with every client stopped, the process-crash durability model, format identification and rollback, and a testable growth bound (#69). Link it from the README, `docs/design-options.md`, and `docs/state-protocol.md`. This withdraws the earlier advice to rely on Git's normal retention grace when maintaining an active store: run pruning maintenance only with every client stopped, and give a `self`-mode project whose maintenance may prune a dedicated store.

- Tests for the acquisition guard contract (#143): invalid UTF-8 release guards, glob characters compared as literal bytes in guards and in stored identities (path release, semaphore release and renewal), a well-formed guard on an absent job or slot, both guards on a path release in either order, malformed renewal guards, and empty, carriage-return, invalid UTF-8, or NUL acquisitions in stored lock and slot records.

- Add a test-controlled clock and blocking gate readiness (#178), both inert unless `GIT_LOCKS_TEST_HOOKS=1`. `GIT_LOCKS_CLOCK=<file>` makes every time read use the file's decimal epoch and makes the `with --wait` and `sem acquire --wait` retry interval and deadline wait for the file to advance; before each wait the CLI writes the instant it waits for to `<file>.ready` when the test made that a FIFO. A `GIT_LOCKS_PAUSE_*` gate writes one line to `<file>.ready` when that is a FIFO, blocking until the test reads it, and then waits for its release with no 30-second cap. Once the test has read a `with`'s clock announcement, INT or TERM ends its wait with exit 130 or 143 and nothing published. A test clock moved backwards during a `with --wait` or `sem acquire --wait` is a `clock` error naming the test clock, raised before the next attempt. A clock file containing a NUL byte is refused. `docs/testing.md` lists every real-time pause that remains in the product and why. `GIT_LOCKS_CLOCK` without the opt-in, an unreadable or non-decimal clock file, and `GIT_LOCKS_CLOCK` with `GIT_LOCKS_NOW` each exit 2. `test/test-clock.py` covers them without a sleep, deadline or wall-clock read. Production timing is unchanged.

- Record the weighted multi-semaphore admission decision (#131) in `docs/decisions/weighted-semaphore-admission.md`: the capability is adopted in the Bash reference by #126 and shipped in 0.9.0. The record covers the `git-locks-slot/2` format, how a 0.8.0 client behaves on a store with weighted records, the client upgrade order, and repeated `--sem`. The README now says that a 0.8.0 client refuses the whole store: `doctor` exits 1 with a `sem-record` finding, and every other command that reads the store exits 2 with `store-read`. A 0.8.0 `with` that was already running when the record appeared, and exits while it remains, exits 125 even when its command succeeded, and its reservations stay held until they expire or are released. It also says that a 0.8.0 client keeps only the last `--sem`, and that every `with` started by a 0.8.0 client must exit before anyone uses weighted slots.

- Freeze the public output contract (#74). Every line shape in `schema/git-locks.schema.json` now has a `title` and the annotations `x-stream` and `x-exit`: for each command that prints it, the stream it uses (inside `with`, every lifecycle line is on stderr and the command owns stdout) and the exit statuses that command can end with. Validators ignore the annotations. `error` lines are split into the exit-2 reasons and `failed` (exit 1); the set of valid lines is unchanged. `$defs/acquisition` states the accepted text rule (one nonempty line with no carriage return, line feed or NUL, compared byte for byte) without the generator's pattern, and `$defs/record` says a record id is neither a reservation lifetime nor a fencing token. `test/output-contract.py`, run by `make test`, runs fixtures for every command outcome against `bin/git-locks` in scratch stores, checks each line's schema branch, stream and exit status, and fails when a line shape, a command that prints it, a documented field, or a `reason`, `state` or `detail` value has no fixture. `sweep` now reports `{"event":"skipped","job":...,"reason":"changed underneath"}` on stderr for an expired lock it saw but could not delete, because it was removed, replaced, or every publication lost to concurrent writers; before, it dropped such a lock silently. The exit status stays 0. `docs/state-protocol.md` states the stored record formats field by field, including `git-locks-slot/1` and `git-locks-slot/2`, and that stored numbers with leading zeros, such as `count: 02`, read as the decimal they spell.

### Changed

- The minimum Git is 2.39.0, not 2.31 (#144). Every store read runs `git symbolic-ref --quiet --no-recurse`, an option Git 2.39.0 added, so since git-locks 0.8.0 every command that reads the store has failed on Git 2.31 to 2.38 with `cannot inspect state root` and exit 2; runtime behavior does not change. `docs/git-compatibility.md` records the evidence: a new CI matrix job builds Git 2.39.0, 2.38.5 and 2.31.0 from SHA-256-pinned kernel.org sources in the guarded worker, runs the 12 plumbing command families with the exact options `lib/` passes and five CLI scenarios (files-backend store, packed root ref, refused symbolic root, literal glob paths, SHA-256 subject beside the SHA-1 store) against each, and runs the contract suite with 2.39.0 and with 2.38.5 first on `PATH`; it passes on 2.39.0 and fails on 2.38.5. The `files` ref backend is supported; `reftable` is unsupported and untested. README.md names the same minimum, and `test/git-floor-docs.py` keeps them in agreement.

- **Breaking:** each `sem` verb refuses every option its synopsis does not list (#188). `sem create` accepts only `--capacity`; `sem acquire` only `--job`, `--holder`, `--ttl` and `--wait`; `sem release` only `--job`, `--record` and `--acquisition`; `sem show` and `sem delete` take no options. Any other of the `sem` options is a `usage` error (exit 2) whose detail names the option, before the semaphore is read or written. They used to be parsed and silently ignored, so `sem create gpu --capacity 2 --ttl 5` succeeded without setting any TTL. Compatibility: a caller that passed an ignored option to a `sem` verb now fails on its first run; drop the option. Documented invocations behave as before. The other commands already refused options they do not take.

- **Breaking:** Bash 4.4 is the minimum supported interpreter (#66). Bash 4.0 to 4.3 crashed in `claim`, `release`, `with` and `doctor` with a raw `unbound variable` error and exit 1, the contention code; every command, including `help`, now refuses them at startup with one JSON error line on stderr naming the minimum and exit 2, before any store is resolved, created or touched. The refusal was plain text and admitted Bash 4.0 to 4.3. README.md, `docs/bash-compatibility.md` and the startup message name the same minimum, and a CI job runs the contract suite under real GNU Bash 4.4 and the refusal under real GNU Bash 4.3, both built from SHA-256-pinned source.

- Run the git hooks on the host without Docker. Pre-commit lints with shellcheck and shfmt (`make lint-host`); pre-push adds the roadmap check. The complete Docker lint and test suite now runs only in CI as the required `lint-and-test` check, so a push no longer waits about five minutes on the shared Docker worker. Fix seven shellcheck 0.11 SC2319 warnings in `test/test.sh`.

- Add the Taskalisk issue templates (feature, bug, decision, research, investigation, spike, task) under `.github/ISSUE_TEMPLATE/`. Each opens with `issue-dag/2` frontmatter so `taskalisk plan` can compile the issue dependency graph; CONTRIBUTING.md describes the fields.

- Make the GitHub issues the task records. Every open issue now carries `issue-dag/2` frontmatter and follows its template; the roadmap cards that had no issue, and the pieces of cards that bundled several outcomes, became issues. ROADMAP.md states that the issue graph is authoritative for scheduling and keeps the cards as the 2026-10-05.3 planning record; `docs/planning/issue-map.md` maps every card and pre-existing issue to its current issue.

- Group the issues into seven milestones (Hardened Bash release, Contracts and operations, Rust core, Rust preview, Rust cutover and release, Gated extensions, Deferred ideas), each with an umbrella issue that Taskalisk reads as a container. ROADMAP.md lists them.

- Split every issue sized above eight hours into issues of eight hours or less, and remove the `.blocked_by` edges another path already implies, so `taskalisk doctor` and `taskalisk plan` report no warnings. Each Prerequisites section keeps the reason for a removed edge.

- The acquisition identifier contract is accepted (#143): identifiers stay opaque, nonempty, valid UTF-8 single lines without carriage return, line feed or NUL, compared byte for byte without normalization. The decision record (`docs/decisions/acquisition-identifiers.md`) says that record object IDs are neither reservation lifetimes nor fencing tokens, cites a test for every row of its required-behavior table, and explains how wrapper and weighted semaphore admission share one acquisition. James Ross accepts it by merging this change; runtime behavior does not change.

- Document a known gap (#130): `sem acquire` accepts `--acquisition` and `--record` but does not enforce them, so a refresh with a stale guard still renews the slot. `docs/usage.md` and the decision record now say so; #130 will make `sem acquire` refuse those options.

### Fixed

- Correct the `sweep` row in `docs/usage.md`: `sweep` removes expired path reservations only; expired semaphore slots are evicted by the next `sem acquire` or `sem release` on that semaphore.

- Correct the upgrade notes: clients older than 0.3.0 do not refuse a migrated store; they ignore the root and grant conflicting claims.

- Correct the 0.9.0 note that older clients refuse the weighted slot record: clients 0.3.0 through 0.8.x refuse it, but 0.1.x and 0.2.x ignore the state root entirely and grant conflicting claims. Never run them against a current store.

- `sem acquire` refuses the release-only guards `--acquisition` and `--record` with a `usage` error (exit 2) that names the option, before it reads the semaphore or writes a reservation (#130). It used to accept them, ignore them, and acquire or refresh the slot, so a caller that passed a stale guard could renew a slot it no longer owned. This closes the known gap documented above: `docs/usage.md` and the decision record no longer carry it. Compatibility: a caller that passed either option to `sem acquire` now fails on its first run; drop the option. `sem release` guards are unchanged.

- `with` runs its command when the system `ps` cannot be executed (#125). On macOS `/bin/ps` is setuid, and a sandbox that forbids setuid exec, such as the Codex `workspace-write` seatbelt, made `with` report `with-failed` with reason `launch` and exit 125 without running the command. It now supervises the command without the terminal foreground handoff, as it already did for a caller outside the terminal's foreground group: it forwards INT and TERM, releases its reservations and returns the command's status. The fallback applies only when `ps` returns status 126 or 127, which the shell reports when it cannot execute it; any other nonzero status, or groups `with` cannot parse, still fails closed. In the fallback Ctrl-Z/resume does not work: after Ctrl-Z and `fg` a command that does not read the terminal stays stopped until Ctrl-C ends the wrapper, and a command that reads the terminal stops again on every resume until the wrapper is ended with `kill %1` (or TERM followed by CONT); `docs/wrapper-lifetime.md` describes both. `ps` is now needed only for the foreground handoff, not required.

## [0.9.0] - 2026-12-03

### Added

- Acquire multiple semaphores, weighted slot counts, and path holds in one `git locks with` publication (#126). Upgrade all clients sharing a store before using weighted slots. Older clients refuse the weighted slot record.

## [0.8.0] - 2026-12-03

This release adds read-only lock inventory via `git locks list --no-init`. It also changes the storage format. Before upgrading an existing store, stop all older clients and follow the offline migration procedure. [Upgrade instructions](https://github.com/git-stunts/locks/blob/v0.8.0/docs/state-protocol.md#upgrade)

- Add the hardening roadmap, typed task cards, common execution prompts, and a versioned dependency graph.

- Keep semaphore release record and acquisition guards separate. Every supplied guard must match its own field, in either option order.

- Derive executable header and full help from canonical command synopses. Document wrapper parents and simultaneous release guards; check the command reference for drift.

### Added

- Add `git locks list --no-init` for inventory reads without creating a missing store (#127). A `store-missing` event and exit 1 distinguish an absent store from an existing empty store.

- Three audit reports under `docs/audit/` from the 2026-10-02 Internal Repository Survey: Day 0 DX and purity (20 findings, TTV 6.3/10), architecture and provenance (16), and ship readiness (15, one Critical: `transact()` retries permanent failures 200 times). Every finding carries an action prompt; the consolidated backlog is filed as #52–#86.
- A calibrated historical directory-token benchmark (#39), comparing released prefix churn, repeated reuse, and live-lock controls. Small real-CLI calibration runs in the suite; large timing runs are informational. The retained macOS run contains 135 observations, including multi-second reads of a released wide-10k store, but it coincided with host memory and disk exhaustion and is kept as a record, not a baseline. The runner ignores inherited `GIT_LOCKS_TRACE`, `GIT_LOCKS_PAUSE_*`, and `GIT_LOCKS_HOME` so test hooks cannot reach timed commands.
- A runnable cooperating-worker example (#40) acquires a path set in the mutation launcher, shows holder/note contention, allows unrelated work, and demonstrates renewal, superseded cleanup, failure cleanup and non-renewing TTL expiry. JSON receipts and behavior tests cover the golden path, agreement with the retained recorded run, an existing-output edge, a stopped run leaving no worker processes, and two concurrent isolated runs. The runbook distinguishes these controlled flows from unresolved #45 coherence work and defines external adoption validation as an unrun experiment.

### Changed

- **Breaking storage format (#45):** reservations now live in one immutable Git tree, published through a conditional update of `refs/locks/state`. Every membership and absence decision uses that root. Disjoint writers replan after contention; semaphore creation no longer mistakes unrelated publication for an existing semaphore. Stop all old clients and use `git locks migrate --offline` to import a healthy legacy store. No daemon or new production dependency is introduced.

- Tests, benchmarks, lint, and CI use one reusable offline Docker worker with copied source, a fresh unrelated Git fixture, no host mounts, and bounded temporary storage. A pinned git-stunts/docker-guard adapter rejects raw test entry points even with Docker/CI environment flags set. Isolation configuration, logs, and explicitly selected evidence are exported before teardown; production dependencies are unchanged.
- **Breaking:** re-claiming a parent's acquisition while any of its descendants remain stored, expired ones included, now exits 1 with a `parent` refusal whose detail is `descendants`. Before, a same-holder re-claim replaced the parent and left its children pointing at a superseded acquisition. Scripts that renew a parent by claiming it again must switch to `extend`, or release or sweep the descendants first (#34).
- The README leads with cooperative path reservations, explains TTL and launcher admission before the first example, and refreshes introductory and wrapper transcripts with acquisition IDs. It clarifies linked-worktree logical ownership, release conditions, and Git concurrent-reader visibility (#37).

### Fixed

- Default store selection refuses an unset or empty `HOME` with a structured `store-read` error before initialization. Explicit stores and nonempty `GIT_LOCKS_HOME` overrides still work without `HOME` (related to #68).

- `doctor` reports an invalid job record without deriving stray-path findings from its unreadable contents. Valid stray and orphan path diagnostics remain available in the same snapshot (related to #75).

- Reject empty or multiline `--acquisition` values in path and semaphore releases. An empty guard previously released the current reservation unconditionally; invalid guards now return exit 2 before changing any reservation (related to #74).

- Reject NUL bytes in batch input before parsing or publication. Stored blobs and failed Git batch diagnostics with NUL bytes fail with structured JSON errors instead of losing bytes or leaking Bash warnings. Batch input uses a direct shell read, so signaling the CLI leaves no input-reader child or named capture file. Private snapshot capture files are removed after success or failure; wrapped-command binary streams remain unchanged.
- Test clocks, pause gates, and trace writes require the literal opt-in `GIT_LOCKS_TEST_HOOKS=1` (#58). Supplied controls without opt-in fail with a structured usage error before store access or command launch. Tests and benchmarks enable controls only in their fixture environments; the flag is protection against accidental configuration, not caller authentication.
- Reservation text and stored authority must be valid UTF-8 (#63). Invalid holder names, notes, paths, acquisition guards, batch input, and store pathnames are refused before publication; doctor can diagnose damaged records. JSON diagnostics preserve valid Unicode and replace invalid bytes with U+FFFD. Valid text is not normalized, and wrapped-command bytes remain the command's responsibility. No production dependency is added.
- Relative store overrides and `GIT_LOCKS_HOME` use the same shared repository anchor as the default store, so workers in subdirectories and linked worktrees coordinate (#60). Discovery/configuration failures return `store-read` before initialization; damaged metadata is not treated as an outside-repository invocation. Newline-containing store selectors are refused without truncation. Existing relative overrides require reviewing the documented upgrade guidance; earlier stores are never merged automatically.
- Dangling and cyclic symbolic state roots fail with `store-read` instead of appearing empty or healthy. Root publication and offline migration disable symbolic-ref dereferencing, preventing a ref introduced after the snapshot from redirecting writes into its target. Docker regressions cover damaged roots, publication interleavings, and packed direct roots.

- Every reservation read and plan validates relationships within its immutable root: matching job/path indexes, existing same-holder acyclic parents, complete semaphore metadata/generations, capacity, and exclusive live prefixes. Damaged authority returns `store-read` before output, object writes, or command launch; ordinary release/sweep do not silently repair it. Doctor remains available and now diagnoses live prefix overlap. Path identity is checked in one batched Git call and reused by the planner.
- Store operations isolate inherited Git environment and system/global configuration after subject discovery. Hook-exported common/object directories cannot redirect reservation writes, the caller's index stays untouched, and `with` preserves the command's original environment. Object replacement cannot hide or rewrite reservation authority. New stores use SHA-1; existing SHA-256 stores remain supported. Doctor reports store-local hook configuration. Calibrated Docker regressions cover environment redirection and immutable object identity.
- `with` acquires paths and an optional semaphore slot in one root publication, refuses reuse of an active job, verifies ownership before launch, and releases only its own acquisitions in one guarded cleanup (#54, #64). Lost reservations and lifecycle failures exit 125 with structured diagnostics. INT/TERM reach the command process group immediately, with a two-second grace period before KILL. Ordinary command status and standard input/output are preserved.
- Renewal refuses expired acquisitions and supports `extend --acquisition` to guard against replacement owners (#65). Liveness and identity are checked again after root contention. Unguarded renewal remains an explicitly documented administrative operation on the current live job. The cooperating-worker example uses the guarded form.
- Store operations disable Git hooks and filesystem-monitor integration per invocation (#59), leaving repository and global configuration unchanged. Doctor reports the configured hook directory, relevant executables, and runtime policy separately from reservation health. Calibrated Docker tests cover seven configuration modes, including `self` and inherited Git configuration.
- First-use initialization prepares a complete bare repository in a private sibling directory before publishing it (#53). Concurrent first users adopt the same completed store; losing preparations are removed. Existing invalid destinations are refused without initialization, Git templates are excluded, and setup failures use structured store errors. Tests include 60 concurrent first-use claims and a forced four-way directory-publication race.
- Publication distinguishes stale roots from operational failures (#52). Permission and unknown Git errors return `store-write` (exit 2) immediately. A busy root lock gets at most six attempts with one unchanged candidate; it is never deleted by acquisition. Blob-write and path-hash diagnostics are structured too. Real permission and lock-file tests verify bounded retries, preserved authority, and bounded record creation across writer commands.
- Time inputs share one decimal parser with signed 64-bit bounds (#55, #56). TTL and wait additions check for overflow before arithmetic; leading zeros are decimal, and malformed clock overrides are rejected before store initialization. System-clock failures and backward steps during waits report structured errors. Publication retries refresh their lease clock and recheck expiry bounds. Tests cover all TTL writers and confirm refused inputs cannot publish or launch a command.
- The full membership observation study is an ordinary test/CI gate (#88). Current-root and stale-root cases cover families, semaphores, and prefixes. Original per-ref counterexample receipts remain historical evidence.

- The README no longer overstates child admission: the parent's liveness and holder are checked at planning time, and the transaction compares the parent's record rather than sending a `verify` line. The claim stanza is marked as simplified (it omits the ancestor-prefix verify and the directory token), directory token refs are noted to outlive a release, and `with` lists `--note` and `--parent` (#37).
- The README states that `with --wait` also waits for a semaphore slot when `--sem` is given, and the `with` command-table row lists `--sem` and the optional paths (#37).
- The README's `with` synopses now list every option the command accepts, including `--note` and `--ttl`, which the example uses.
- A controlled membership-observation study (#38) enumerates mixed before/after refs for families, semaphore slots and prefix descendants. Real Git transactions leave independent invariant violations in 21 of 84 synthetic cases. The fixture retains exact observations and transaction receipts, calibrates its independent oracle, and returns exit 1 when it exposes a safety failure; any harness fault, anticipated or not, exits 2. The ordinary test suite runs the oracle calibration and verifies the committed receipt hashes. No live Git race is claimed and no production fix is included; #45 tracks the unresolved correctness work.
- Parent acquisition replacement (#34) now refuses while any descendants remain stored, including expired descendants. This applies to the same holder, changed holders, reparenting and batches. Renew parents with `extend`, or release/sweep descendants before replacing them. Leaf replacement followed by new child admission remains supported. Admission rejects self-parenting and indirect cycles, verifies observed ancestor records in its transaction, and reports schema-valid `parent` refusals with `cycle` or `descendants` detail. The `claim` help text and the README command table state both rules. Regression tests cover unchanged refs and the reported `detail` on refusal, renewal/recreation, both child-admission race directions with their final records, and 192 seeded operations whose outcomes and refusal reasons are checked against an independent family model.
- Semaphore capacity is validated as a bounded positive decimal and normalized before storage, arithmetic, and JSON serialization. Leading-zero values such as `01`, `08`, and `010` keep their decimal meaning, including when reading metadata written by older versions. Invalid stored capacities fail with `store-read` (#35).
- `doctor` reads a stored semaphore capacity with the same decimal rule. Before, a legacy `08` printed a bash arithmetic error, `010` was compared as octal eight (so nine live slots were a false `sem-capacity` finding), and a capacity past 2^64 wrapped around to a small number instead of being a `sem-record` finding.
- Validate authoritative lock and semaphore records before normal reads or planning (#33). Corrupt records now produce a structured `store-read` error with exit 2 before any success output or mutation. Doctor shares the decoder and safely reports malformed numeric fields; generation tokens remain opaque. Stored decimal fields normalize leading zeros and reject values outside the nonnegative signed 64-bit range. Child admission refuses a parent whose family generation cannot advance without overflow.
- `sem list` no longer reads the slot of a job named `meta` as a second semaphore. It matched any ref ending in `/meta`, so `refs/locks/sem/gpu/slots/meta` printed a `gpu/slots` line with an empty capacity, which is not valid JSON. Snapshot validation splits semaphore refs the same way, so such a slot is validated as a slot rather than as metadata.
- Path normalisation preserves literal `*`, `?` and bracket characters instead of expanding them against files in the working tree.
- Unicode integration tests select an installed UTF-8 locale (probing for one where there is no `locale` command, as on musl), keep JSON stdout separate from shell diagnostics, and report an explicit skip when no UTF-8 locale is available; `GIT_LOCKS_TEST_REQUIRE_UTF8=1`, set in CI, turns that skip into a failure.

## [0.7.0] - 2026-09-16

### Added

- Prefix locks (#6). A path ending in `/` is a prefix: `claim --job build dist/` covers every path under `dist/`, so `with --job build dist/ -- make` now protects what it names. A claim on a path under a live prefix held by another job is refused `via` the prefix; a claim on a prefix over a live lock under it is refused `via` that path; `check` reports the same `via`. Expired locks in the way are evicted as before. The same job may claim under its own prefix. `dist` without the slash is the directory entry itself, a different key, and is not covered.
- Overlap inside one `batch` is decided while planning, before any transaction: two records of different jobs may not claim a prefix and a path under it (the records are not in each other's snapshot, so neither the ancestor verify nor the descendant scan can see the other). The loser is a `duplicate` refusal naming the path and the record that covers it, and the batch lands nothing. One job may still hold a prefix and a path under it.
- How the race closes: prefixes above a wanted path are verified inside the transaction (absent, or unchanged), and every claim moves a directory token ref (`refs/locks/dirs/<hash of the prefix>`) for each directory above its paths by compare-and-swap from the value its snapshot saw. A prefix claim's scan of what is under it and a path claim's check of what is above it therefore cannot both be stale: one of the two transactions fails and re-plans with the other in view. Both orders are forced in the suite with the before-commit gate. The cost is one extra ref transition per directory level on every claim, and two claims under one directory can now collide once and re-plan; `doctor` knows the token refs.

### Changed

- A trailing slash is no longer stripped by normalisation; it is the prefix marker. Before 0.7.0, `dir/file/` named the same key as `dir/file`; now it asks about, or claims, everything under `dir/file`. Every other normalisation rule is unchanged (`dir//` and `./dir/./` are the prefix `dir/`).

## [0.6.0] - 2026-09-16

### Added

- `--note <text>` on `claim` and `with`, and `note:` in a batch record: one line saying why the lock is held (#8). It is stored in the record and carried on every line that names the lock: the claim line, `show`, `list`, `check` on a held or expired path, and the refusal another claimant gets, which can now read "held by alice: building the release bundle" rather than just "held by alice". `extend` and a child admission keep it. Optional in the schema; absent when none was given.

## [0.5.0] - 2026-09-16

### Added

- `git locks doctor`: a read-only invariant check of the store (#19). One `finding` line per broken invariant as it is found, then one `doctor` line with the store, the reading basis (refs and records in the one snapshot it read, and the clock), the checks run, the count and the verdict. The invariants: every job record decodes and names its own job; every path a record lists has a path ref pointing at that record; every path ref points at a record some job ref points at, and that record lists the path; every child's parent exists, is live and has the same holder, and no parent chain cycles; every semaphore has meta and gen, its records decode, and its live slots fit its capacity. Exit 0 healthy, 1 with findings, 2 when the store cannot be read, which is never reported healthy. Paths are hashed in one `hash-object` process, so the process count does not grow with the store. Nothing is repaired: diagnosis is the whole command.

## [0.4.0] - 2026-09-16

### Changed

- The script is built. `bin/git-locks` is assembled by `scripts/build.sh` from `lib/*.sh` in numeric order, with the schema module generated from `schema/git-locks.schema.json`; `make build` writes it, and the test suite refuses a committed `bin/git-locks` that is not byte-for-byte what `lib/` builds (#11). The installed artifact, the release asset and `make install` are unchanged: one file.
- `list` renders without forking. Record fields, paths, the clock and JSON arrays have `printf -v` forms (`field_v`, `record_paths_v`, `now_v`, `json_paths_v`) and the render path uses only those, so each record is parsed once and a list of n locks is O(n) bash with no processes per line; `GIT_LOCKS_TRACE` writes one `parse <oid>` line per record and the suite counts them (#24).
- The snapshot reads `cat-file --batch` output with `read -N` instead of slicing the captured text, which was quadratic in the store size. Measured on 500 locks (macOS, bash 5.3, same store, before and after): `list` 6.75 s to 0.58 s; `check` 0.87 s to 0.28 s; `show` 0.85 s to 0.25 s; `claim` about 1.0 s to 0.33 s. The 0.07 s figures the README carried for 0.3.x were not reproducible on that store and are withdrawn.
- One clock reading per invocation (`now_v` caches it), so every `remaining` in one `list` is computed against the same instant.

### Fixed

- A `--ttl` with a leading zero was octal in arithmetic (`010` gave eight seconds; `08` failed); ttl values are decimal everywhere (`claim`, `batch`, `extend`, `sem acquire`, `with`).
- Parsed record fields are stored whole, keyed by record and field name, so no byte in a holder can read as a field delimiter (the first cut of 0.4.0 joined them with control bytes). A holder is one line; `sem acquire` and `with` now refuse a newline in it as `claim` already did.
- A `batch` record with only `parent:` or `ttl:` was skipped as empty and its parent leaked into the next record; it is malformed now.
- `sweep` deletes only the record it saw expire: a lock renewed between its read and its transaction is left alone.
- `with --sem` validates its arguments before acquiring anything, and arms its release traps before the first acquisition, so a signal during the wait for the path lock gives back the slot already taken.
- `check` reads the clock in the parent shell, so `remaining` and `state` on one line agree.
- `version` refuses extra arguments like every other command.

## [0.3.2] - 2026-09-16

### Fixed

- Every read phase loads the snapshot in the parent shell first (#23's trace found five reads per retry: after an invalidation each `$(…)` took its own). A waiter now takes exactly two reads across a release it could not see at first, the stale one and one fresh one; that is a forced, traced test for both `sem acquire --wait` and `with --wait`.

### Changed

- Tests assert on parsed fields (`jfields key=value…`) instead of exact JSON substrings, so key order is not part of the contract (#15); schema validation remains the structural guard.
- Two more test hooks: `GIT_LOCKS_PAUSE_AFTER_READ=<file>` pauses after every store read, `GIT_LOCKS_TRACE=<file>` appends one line per read.

## [0.3.1] - 2026-09-15

### Fixed

- Acquisition identity survives renewal. 0.3.0 used the record oid as the acquisition's identity, so an `extend` inside a `with` changed the oid and the wrapper's own release then reported "superseded", leaving the lock until expiry. Records now carry an `acquisition` id, minted by a claim and kept by `extend` and by a child admission's rewrite of the parent; `release --acquisition <id>`, `sem release --acquisition <id>` and `with` release by it. `record` stays as the oid of the current record version. Reproduced first: `with` running `extend` inside its command, then a check that the path is free.

### Added

- A second forced interleaving in the suite: a renewal committed between a release's read and its commit; the release re-plans and the renewed lock is gone.
- README carries measured timings on 500 locks and says plainly that process count is not time.

## [0.3.0] - 2026-09-15

The correctness release. An outside review of 0.2.1 found five defects under the guarantees and asked three questions; each defect was reproduced as a failing test before it was fixed, and README's "The contract" section carries the answers.

### Changed (breaking)

- JSON Lines everywhere: `--text` is gone. `help` and `<cmd> --help` print a `usage` object (also on a usage error, to stderr); `schema` prints the schema as one line; every error is `{"event":"error","reason":…,"detail":…}`.
- `claim`, `list`, `show` and `sem acquire`/`sem show` lines carry `record`, the object id of the acquisition. `release --record <oid>` and `sem release --record <oid>` release only that acquisition, else `nothing` with `reason: superseded`. `with` releases by record.
- A child admission rewrites the parent's record (a `family` generation) and moves the parent's refs to it, so a release or sweep planned against the old parent fails and re-plans when a child arrived meanwhile. A batch child under a same-batch parent with a different holder is refused; it used to be accepted.
- Claim-time eviction of an expired lock terminates its whole family, the same operation release and sweep use.
- Path normalisation removes empty and `.` segments and a trailing `/`, so `dir//file`, `dir/./file` and `dir/file/` are one key.

### Fixed

- A failed store read (`for-each-ref`, `cat-file --batch`, a missing or malformed object) is `{"event":"error","reason":"store-read"}` with exit 2; it was reported as free.
- Every write is compiled into one transition per ref; transactions no longer contradict themselves (two-path eviction of one expired job, two children of one parent in a batch, re-acquiring an expired slot under the same job id all failed with "multiple updates for ref").
- `sem acquire --wait` refreshes its read on every attempt; it could time out after another process released.
- JSON escaping covers every control character and git's multi-line diagnostics (#13).
- `with` releases the acquisition it made, never whatever wears the job name.

### Added

- `GIT_LOCKS_PAUSE_BEFORE_COMMIT=<file>`: a test-only gate on every transaction, used to force the child-under-release interleaving deterministically.
- The test suite refuses to run with `HOME` or `GIT_LOCKS_HOME` under the real home; `make test-docker` runs it in the official bash image.

## [0.2.2] - 2026-09-15

### Changed

- `make install` copies `bin/git-locks` into `$(PREFIX)/bin` instead of symlinking it. The symlink made the development checkout live for every consumer on the machine: while the v0.2.1 refactor was in progress on a branch, a downstream project's pre-commit hook ran the half-fixed script and its lock step failed once. An installed binary is now a snapshot of the checkout it was installed from; upgrade by re-running `make install`.

## [0.2.1] - 2026-09-15

### Changed

- One git process per protocol per command, not per object (#12). Every invocation takes one snapshot of the store, `for-each-ref` over `refs/locks/` plus one `cat-file --batch` for every blob, parsed in bash; reads come from that snapshot and every transaction invalidates it. The store lookup went from four processes to two. Measured on 50 locks: `list` 305 processes to 4, `check` on three paths 19 to 7, a three-path `claim` 13 to at most 10. The bounds are tests, run with a git shim that counts spawns. The pattern is @git-stunts/plumbing's persistent cat-file session, in bash.
- Requires bash 4 or newer (associative arrays); the script refuses older shells with a message. `LC_ALL=C` inside the script, so string offsets are byte offsets.

### Changed

- README rewritten as a guided explainer: one running example (alice, bob, one path) followed from claim to semaphore, with real transcripts and five Mermaid figures (rendered and checked) showing the store's refs and blobs as claims, refusals, releases and slots happen. The command reference and install, develop and limits sections stay at the end.

## [0.2.0] - 2026-09-15

### Added

- Capacity semaphores: `sem create <name> --capacity <n>`, `sem acquire` (with `--ttl` and `--wait`; re-acquire refreshes the job's own slot), `sem release`, `sem show`, `sem list`, `sem delete`. A slot is a ref under `refs/locks/sem/<name>/slots/`; every transaction on a semaphore compare-and-swaps its `gen` ref, so racers beyond capacity fail and re-read; a lost swap is retried, a full semaphore is refused with `capacity` and `live`. Expired slots free their capacity and are evicted by the next transaction.
- `with --sem <name>`: take a slot around a command, with or without paths; released on exit, failure, or a signal.
- Schema: `sem_line`, `sem_event_line`, and the `capacity`, `exists` and `live` refusals. 238 checks.

## [0.1.0] - 2026-09-15

### Added

- Parent/child locks: `claim --parent <id>` (parent live, same holder, verified inside the transaction); `release` and `sweep` take every descendant with the parent in one transaction and report them as `cascaded`; `list`, `show` and `claim` lines carry `parent`.
- All or nothing across several locks: `batch` claims every record on stdin in one transaction or none; `release --job a --job b` releases several jobs, with their families, in one transaction.
- `show --job`, `ttl --job`, `extend --job --ttl`: one lock in full with the seconds it has left, just the seconds, and an atomic expiry move. `list` and `check` lines carry `remaining` too.
- `with --job --holder [--ttl] [--wait] <path>... -- <command>...`: claim, run the command, release (on failure and on INT/TERM too), exit with the command's status; `--wait` retries once a second. The wrapped command owns stdout; git-locks reports on stderr.
- Works outside a git repository: the default store is keyed on the directory when there is no repo.
- A `release` job on push to `main`: when `VERSION` has no tag, tag `v<version>`, publish a GitHub release with that CHANGELOG section as notes and the script plus schema attached.
- JSON Lines by default on every command, one object per result written as each result is known, refusals as objects on stderr; `--text` for the human form. `git locks help` and `<cmd> --help` exit 0; `git locks version`.
- The public output schema, `schema/git-locks.schema.json` (JSON Schema 2020-12), printed byte-for-byte by `git locks schema`; the test suite validates every emitted line against it.
- The store: locks live in a bare repository at `~/.git-stunts/locks/<absolute path of the main repo>` by default, created on first use, shared by a repo's linked worktrees, so the project's own refs stay clean; `GIT_LOCKS_STORE=<path|self>`, `git config locks.store`, and `GIT_LOCKS_HOME` override it; `git locks store` prints what resolved.
- `git locks claim | release | check | list | sweep`: path locks stored as git refs (`refs/locks/jobs/<job>`, `refs/locks/paths/<hash>`) pointing at a plain-text record blob; a claim is one `git update-ref --stdin` transaction, atomic across its paths and across racing claimants; a refused claim names the holder; expiry with a default four-hour TTL; re-claim by the same job replaces its path set; expired locks are claimable over and swept on demand.
- `test/test.sh`: 194 checks in pure bash, including twenty concurrent claimants producing exactly one winner.
- `make lint` (shellcheck with every optional check, shfmt) and `make test`; git hooks under `scripts/hooks/`; GitHub Actions running both.
