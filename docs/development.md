# Development and releases

Source files are in `lib/`, with modules in numeric order.
The build combines these fragments with `schema/git-locks.schema.json` into `bin/git-locks`.
The repository commits this script so installation needs no runtime assembly.

## Change and verify

1. Edit the relevant modules in `lib/`.
2. Run `make build`.
3. Run the relevant checks through the [isolated Docker runner](testing.md).
4. Commit the source and generated script together.

```sh
make build
make lint
make test
```

The host needs Docker, Python 3, and Git for tests and lint.
Production git-locks does not need Docker or Node.
The guarded runner reuses one worker and toolchain image, limits resources, and exports receipts.
Read [test isolation and resource limits](testing.md) before a broad test or benchmark run.

The suite checks that the committed script matches the build output.
Lint examines the assembled script because individual source fragments do not parse independently.
The build generates the schema module from the schema file.
Tests compare `git locks schema` with that file and validate their observed output.

The Unicode integration test selects an installed UTF-8 locale.
Without `locale`, it probes `C.UTF-8` and `en_US.UTF-8`.
It checks JSON stdout separately from shell diagnostics.
If no suitable locale exists, it reports a skip with the prerequisite.
`GIT_LOCKS_TEST_REQUIRE_UTF8=1` makes that skip a failure; CI requires it.

Optional repository hooks run host lint (shellcheck and shfmt, no Docker) before commit, and host lint plus the roadmap check before push. The complete Docker lint and test suite runs only in CI, as the required `lint-and-test` check:

```sh
git config --local core.hooksPath scripts/hooks
```

The hooks remove inherited Git repository variables before they invoke checks.
The Docker runner copies inputs without host Git metadata or host mounts.

## Rust core crate

`crates/git-locks-core` is a non-default Rust crate in a Cargo workspace at the repository root. It reads the entries and blob bytes of one `refs/locks/state` root through Git CLI plumbing, with the same isolation as `store_git` in `lib/040-the-store.sh`. It is not installed, and neither `bin/git-locks` nor the Bash tests call it. Its tests compare its reads with `git ls-tree -r` and `git cat-file blob` on stores written by `bin/git-locks` in SHA-1 and SHA-256, and cover the damaged roots, hostile environments and hooks of `test/root-refs.py`, `test/store-environment.py` and `test/store-hooks.py`. It refuses every entry the Bash `snapshot` refuses during its read: a mode other than `100644`, a non-blob, a name outside `^[A-Za-z0-9][A-Za-z0-9._/-]*$` or with an empty, `.` or `..` component, a duplicate name, and a record containing a NUL byte.

`decode` turns that raw snapshot into typed lock, semaphore-metadata and slot records without running Git. Each record keeps its blob's exact bytes and object ID (`RawRecord`) beside the values checked from them, so a stored `expires: 0042` is the number 42 while its bytes still hash to the entry's object ID; acquisition identifiers compare byte for byte. It parses records as `parse_record` in `lib/050-the-snapshot.sh` does and refuses every record and entry that `validate_record` and the per-entry checks of `validate_snapshot` in `lib/055-record-validation.sh` refuse, with a typed `ReadError::Record` whose class separates an unsupported format (an unknown entry or another schema) from a malformed record, and whose `RecordError` renders exactly the Bash reference's `store-read` detail. `ReadError`'s own `Display` puts the class (`malformed record: ` or `unsupported format: `) in front, so a caller that reports `store-read` uses the `RecordError` text as the detail. `crates/git-locks-core/tests/support/rejections.rs` lists each refusal with its Bash detail; `tests/decode.rs` runs it through the decoder and `tests/read_state.rs` through `bin/git-locks` in both hash formats. `Plan` holds one final transition per entry against the observed root with the contradiction rules of `plan_set` in `lib/060-the-transition-plan.sh`; `Plan::redirect` is the only way to turn a planned delete into a write, as a re-claim of an expired lock's path needs.

`src/predicates.rs` defines each reservation invariant once: liveness (`is_live`, `expires > now`; equality is expired) and the time left (`remaining`, 0 once expired), path coverage (`ancestors`, `covers`), family admissibility (`holders_agree`, `on_parent_cycle`, `has_children`, `family_admissible`) and semaphore room (`live_slot_count`, `within_capacity`, `has_room`). One evaluation applies them to a decoded `State` in the phase order of `validate_relations` in `lib/057-state-invariants.sh`, in two modes. `validate_relations` is the mutation mode: it stops at the first violation with `ReadError::Relation`, whose `Violation` renders the Bash `store-read` detail. `diagnose_relations` is the diagnosis mode: it returns every `Violation`, each with the code the Bash `doctor` reports (`parent-missing`, `parent-expired`, `parent-holder`, `family-cycle`, `path-ref-missing`, `path-ref-elsewhere`, `path-ref-orphan`, `path-ref-stray`, `path-overlap`, `sem-meta`, `sem-gen`, `sem-capacity`). `parent-expired` is the one diagnosis-only finding: a child of an expired parent is valid state that sweep removes. Both modes take the store's path hash as a function, because a `paths/` entry is named by the blob object ID of the path in the store's hash format. `crates/git-locks-core/tests/support/relations.rs` pairs each relationship fixture with its Bash detail and `doctor` codes; `tests/relations.rs` runs it through both modes and `tests/read_state.rs` through `bin/git-locks list` and `doctor` in both hash formats. A crate test fails if a statement outside `src/predicates.rs` compares a value it names `expires` (by operator, ordering method, `min`/`max` or subtraction); a comparison through a renamed variable is out of its reach, so new liveness checks are also reviewed against the module. The module forbids printing, exit, panics, unchecked indexing and unchecked arithmetic. The relationship checks follow `validate_relations` on the current default branch, including weighted slot counts, rather than the `ad762cf` text the issue cites. They read a semaphore's metadata, generation and slots only from the exact `sem/<name>/meta`, `sem/<name>/gen` and `sem/<name>/slots/<job>` entries, as `validate_relations` does; the Bash `doctor` reads a bare `sem/meta` or `sem/gen` entry as that semaphore's metadata or generation and so reports some roots that `validate_relations` refuses as healthy ([#213](https://github.com/git-stunts/locks/issues/213)). The table records those `doctor` codes beside the Rust ones.

`src/claim.rs` plans `claim` and `batch` as pure functions ([#71](https://github.com/git-stunts/locks/issues/71)). `plan_claim` and `plan_batch` take a decoded `State` that passed `validate_relations`, the requested claims (`ClaimRequest`: job, holder, expiry, optional parent and note, a fresh acquisition identifier, normalized paths), the clock and the store's blob hash, and return a `Planned`: a `Plan`, one `Decision` per claim and the bytes of every record blob the plan writes. They follow `plan_claim` and `plan_family` in `lib/090-claim-planning.sh`, `bump_parent`, `plan_terminate` and `record_text` in `lib/080-families.sh` and `plan_batch` in `lib/100-batch.sh` step for step: batch overlap, the proposed ancestry (each stored ancestor verified, a cycle or the replacement of a lock with children refused), the parent rules, the wanted paths, the prefixes above them, the stored paths under a wanted prefix, the directory generation entries, the job's own entries, and the termination of expired locks in the way, whose wanted paths pass to the new record through `Plan::redirect`. A `Decision` is `Granted` with the fields of the Bash `claimed` line or `Refused` with every `Refusal` the Bash reference prints, in its order: a held path (holder, optional note, job, optional `via`, expiry), `duplicate` (optional `via`), or `parent` with detail `cycle`, `descendants`, `holder`, `missing` or `expired`. A refusal is a decision; a batch is all or nothing, so the plan and blobs are empty unless every claim is granted. `PlanError` is what makes Bash `fail` instead: contradictory transitions (one job twice in a batch, a claim evicting a job a later claim renews, or two jobs of one batch claiming the same path of one expired lock, which Bash also fails on where a free path would get a `duplicate` refusal), an exhausted family generation, or a new record that breaks a record rule. Liveness, coverage and family rules come from `src/predicates.rs`. The module names no backend item and forbids printing, exit, panics, unchecked indexing and unchecked arithmetic; Rust cannot forbid one module of a crate from naming another's public items, so `tests/claim.rs` checks the module's source against an allow-list instead: every `use` names an item `src/lib.rs` re-exports from the decode, plan or predicates modules, `std::collections` or `std::fmt`, and the only other paths are `std::slice::from_ref` and `std::error::Error`. `tests/support/claims.rs` pairs a fixture with the Bash line for each refusal; `tests/claim.rs` checks the Rust decisions against those lines, the hand-written plans of the golden and edge cases, and a property test that applies every granted plan to a random valid root and checks the successor with `validate_relations`; `tests/read_state.rs` checks the lines against `bin/git-locks claim` and `batch`, and compares the entries a prefix claim changes, directory generation entries included, with the Bash reference's. `tests/claim.rs` is the planner test seam [#81](https://github.com/git-stunts/locks/issues/81) asked for, for claims.

`src/semaphore.rs` plans semaphore commands the same way ([#132](https://github.com/git-stunts/locks/issues/132)). `plan_sem_create`, `plan_sem_acquire`, `plan_sem_release` and `plan_sem_delete` take a decoded `State` that passed `validate_relations`, a parsed request, the clock and (except delete) the store's blob hash, and return a `SemPlanned`: a `Plan`, one `SemDecision` and the record blobs the plan writes. `view_sem` returns the `SemView` that `sem show` prints (capacity, live count, generation entry and live slots), or `None` for a missing semaphore. They follow `sem_read`, `sem_plan_evict_expired`, `sem_plan_generation`, `plan_sem_acquire`, `sem_release_attempt`, `sem_show_line` and the `create` and `delete` verbs of `cmd_sem` in `lib/170-semaphores.sh`. A `SemAcquire` names one or more semaphores (`SemClaim`, each with an optional slot count), all in one plan, or a refusal for the first semaphore, in request order, that is missing or lacks room, with an empty plan, as the semaphore loop of `with_acquire_once` in `lib/160-with.sh` does. The planner follows the `sem acquire` refresh rule: it does not refuse a job that already holds a live slot of a requested semaphore. The `active` refusal that `with_acquire_once` checks first, and path admission, belong to the wrapper's caller ([#14](https://github.com/git-stunts/locks/issues/14)). For each, the other jobs' expired slots are evicted, the job's own slot moves to the new record in one transition, the generation entry moves to a blob of the caller's fresh token, and the metadata is verified, so a concurrent change to the semaphore changes the root the plan was made against. A live slot of the job is refreshed: it keeps its acquisition, and its count unless the claim names one; after expiry the caller's fresh acquisition is used. Room is `has_room` over the weighted live count without the job's own live slots. A count above one writes `git-locks-slot/2`. A release deletes the job's slot, live or expired, only when each given guard matches its own field (the record guard the slot's object ID, the acquisition guard its acquisition); otherwise it decides `nothing`, with `superseded` when a guard differs. The decisions carry the fields of the Bash `created`, `acquired`, `released`, `nothing` and `deleted` lines and the `missing`, `exists`, `capacity` and `live` refusals. `SemPlanError` covers what the Bash parser refuses before planning (a semaphore named twice, a count outside 1 through 4,294,967,295), a generation token that would leave the entry unchanged, an overflowing live count, and a record that breaks a record rule (a zero capacity, one above `INTEGER_MAX`, an invalid name or holder); every record a plan writes is decoded before it is planned. A stored capacity or `count` with leading zeros, such as `02`, reads as its decimal value, as `decimal_uint` reads it, and every record the planners write holds canonical numbers, the rule [`state-protocol.md`](state-protocol.md) states. The module meets the same allow-list as the claim planner. `tests/support/semaphores.rs` pairs each fixture with the Bash line it prints; `tests/semaphore.rs` checks the Rust decisions against those lines, the hand-written plans of the golden and edge cases, and a property test that applies every plan to a random valid root with weighted and expired slots and checks the successor with `validate_relations`, so no plan exceeds a capacity; `tests/read_state.rs` checks the lines against `bin/git-locks sem` and `with` in both hash formats.

`GitCli`, the crate's `Backend`, publishes in tests only. `write_blob` writes record bytes with `hash-object -w --no-filters --stdin`. `publish` takes the observed root (or none), entry edits (a path with a blob ID, or a delete) and an optional deadline. It refuses an expected root or blob ID whose length or lowercase hexadecimal form does not match the store's object format, and an entry path outside the read's name rule, before writing anything, and checks with `cat-file --batch-check` that every object an edit puts is an existing blob. A `Delete` of an absent entry changes nothing. It builds the successor in a private index under the store environment's `TMPDIR` (`read-tree`, `update-index --index-info`, `write-tree`, as `state_tree` in `lib/045-state-tree.sh` does), removes the index on every path, and publishes with `create` or `update refs/locks/state <new> <old>` in one `update-ref --no-deref --stdin` transaction with `core.filesRefLockTimeout=0` and `core.packedRefsTimeout=0`, as `transact` in `lib/060-the-transition-plan.sh` does. The result is `Published`, `RootMismatch` (Git refused the expected old value, so the caller replans), `LockBusy` (the ref lock stayed held through every retry of the same candidate; the lock file is left in place), `Failed`, or `Uncertain` (`update-ref` was killed at the deadline after it started, or contact with it was lost, so the root may have moved). The last three report `store-write`. The deadline kill is `SIGKILL`, so a `refs/locks/state.lock` that `update-ref` held may remain, and later publications report `LockBusy` until it is recovered; the backend never removes it. After the kill, the backend waits for Git's output pipes to close, which assumes that no grandchild holds them; the Git subcommands it runs, with hooks off, start none. Classification matches Git's `LC_ALL=C` messages as `publication_conflict` and `publication_lock_busy` do. `Backoff` paces retries with jittered exponential backoff under a `RetryPolicy` (attempts, minimum and maximum pause, total time) and an optional caller deadline, measured on a `Clock` so that tests use a fake clock; callers' replan loops use the same type. `tests/publish.rs` covers both hash formats.

Internal differences from the Bash reference, for the parity verdict ([#153](https://github.com/git-stunts/locks/issues/153)); none changes which roots either implementation accepts:

- `validate_record` writes each canonical number back into `R_FIELD`, whose contract is to hold the stored text, so the field no longer matches the bytes the record's object ID names. The Rust records keep the stored bytes and the canonical numbers apart.
- `plan_claim` in `lib/090-claim-planning.sh` assigns `T_AFTER` directly to hand an evicted lock's path to the new lock, outside `plan_set`'s checks. The Rust plan does it through `Plan::redirect`, which applies the same checks.
- When several entries are refused, `validate_snapshot` reports the first in its associative array's hash order, and `decode` the first in snapshot (tree) order, so the two may name different entries in the `store-read` detail. Both refuse the root.
- In its first phase `validate_relations` visits jobs and semaphore slots in hash order, and `check_path_overlaps` visits paths in hash order; the Rust evaluation visits them in byte order and checks the live slot count's overflow in its semaphore phase. On a root with several violations the two may report different ones first. A cycle's detail names the job where the Rust walk starts, which is on the cycle (`job a: cycle through parent a`); Bash may start from a job that leads into it.
- `diagnose_relations` returns findings in the evaluation order above, not in the Bash `doctor`'s order (path index, overlaps, families, semaphores), and on a root with a bare `sem/meta` or `sem/gen` entry its codes differ from the Bash `doctor`'s, which has the bug in [#213](https://github.com/git-stunts/locks/issues/213). The mutation verdict and detail still match `validate_relations`.
- The Rust `covers` counts a key as covering itself; the Bash `covers` in `lib/030-time-refs-records.sh` asks whether a prefix lies strictly above a path. The claim planner excludes the equal key where Bash's `covers` does.
- When a claim's path overlaps several paths of earlier claims in one batch, `plan_claim` prints the `duplicate` refusals in its `BATCH_PATH` associative array's hash order, and the Rust planner in byte order of the earlier path. Both refuse the batch.
- `plan_family` refuses `cycle` when any ancestor repeats on the proposed chain; the Rust planner asks `on_parent_cycle` whether the chain returns to the claiming job. On a root that passes `validate_relations`, and with every earlier claim of the batch already checked, only a chain through the claiming job can repeat, so the two refuse the same claims.
- `gen_blob` draws a semaphore's generation from the clock, the process ID and `RANDOM`; the Rust planners write `generation <token>` from the caller's token and refuse a token whose blob the generation entry already names.
- `sem_show_line` prints each live slot's `remaining` seconds; `SlotView` carries the expiry, and the `sem show` port ([#149](https://github.com/git-stunts/locks/issues/149)) derives `remaining` through the predicates module, which alone subtracts from an expiry.
- `create` in `cmd_sem` expects the generation entry absent; the Rust planner expects the value the snapshot shows. On a root that passes `validate_relations`, a semaphore without metadata has no generation entry, so the two agree.
- `transact` retries a busy ref lock six times with five flat 20 ms pauses. `GitCli` makes at most six attempts with `RetryPolicy::LOCK_BUSY`'s jittered pauses of 10 to 40 ms, and no pause ending more than one second after the first attempt, so that publishers waiting on one lock do not retry in lockstep (git-stunts/locks#62).

`rust-toolchain.toml` pins Rust 1.96.0. The crate has no dependencies, and `Cargo.lock` is committed; every Cargo command passes `--locked`.

Build and test the crate only in the guarded runner that every flyingrobots Rust repository uses: `bin/devrun` from [flyingrobots/devcontainers](https://github.com/flyingrobots/devcontainers), with the `flyingrobots/rust-dev` image whose tag equals the pinned toolchain. Do not run Cargo on the host. Clone it to `~/git/devcontainers`, the Makefile default, or set `DEVRUN` to its `bin/devrun`, and build the image once:

```sh
~/git/devcontainers/scripts/build-image 1.96.0
make rust-test                      # the committed HEAD; RUST_COMMIT=<sha> pins another commit
make rust-dev                       # uncommitted work, marked unpinned
```

Both targets run `make rust-container` in the container: `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`. `rust-test` is a `--commit` run with a dependency fetch phase, which is the form that counts as merge-gate evidence; `devrun` prints the run, the source and the result.

Build output goes only to the image's `CARGO_TARGET_DIR`, `/target`, which `devrun` backs with a named Docker volume per worktree: `locks-target-pinned-<key>` for `rust-test` and `locks-target-<key>` for `rust-dev`. Nothing is written under the checkout, and `/target/` is ignored in case a build runs there by mistake. Remove the volumes of deleted worktrees with `bin/devrun --gc locks`. The devcontainers hygiene rules set a 20 GiB budget per project for these volumes; `devrun` does not enforce that cap yet (flyingrobots/devcontainers#5). Do not run `rust-container` on the host: it builds into the host's default `target/`.

### Rust preview binary

`crates/git-locks-core/src/bin/git-locks-preview` is the non-default Rust preview of `git locks` ([#68](https://github.com/git-stunts/locks/issues/68)). `make install` does not install it, and nothing calls it. It parses the whole argument vector against the synopses and grammar of the [input contract](contract.md) into a typed request before it reads the environment's store selection or any store, and turns every refusal into one `usage` error line that names the offending argument. `help`, `version`, `schema` and every `<command> --help` print the text of the built `bin/git-locks` (the usage heredoc, `sub_usage_text`, `VERSION` and the one-line schema), embedded at compile time, so `lib/000-prelude.sh` and `schema/git-locks.schema.json` stay the single sources; rebuild the preview after `make build`. Every other command then checks what `main` in `lib/990-main.sh` checks before store discovery (the test-control opt-in, `GIT_LOCKS_NOW` and `GIT_LOCKS_CLOCK`), the clock-relative `--ttl` and `--wait` limits, and, when neither `GIT_LOCKS_STORE`, `GIT_LOCKS_HOME` nor `HOME` is set, whether `locks.store` selects a store, as `resolve_store` would; it then returns the stable error `<command> is not available in this preview; use bin/git-locks`, exit 2, until its port merges. A returned `Decision` holds the lines, each with its stream, and the exit status; it is the emitter every later port uses.

`store` is ported ([#84](https://github.com/git-stunts/locks/issues/84)). The crate's `select_store` does what `resolve_store`, `create_store` and `validate_store` in `lib/040-the-store.sh` do: subject discovery and the `locks.store` read run Git with the caller's environment, including the refusal to fall back beside damaged repository metadata; the selector precedence, relative anchors, trailing-slash normalization and the newline and UTF-8 refusals match; `git init` and the bare-repository check run through the isolated store plumbing; and `mkdir -p`, `mktemp -d`, `mv -n` and `rm -rf` run as the same commands. Every one of those commands runs with `LC_ALL=C`, which `lib/000-prelude.sh` exports for the whole Bash script, so concurrent initializers and failure details behave as the reference's in any caller locale. It reports the selector (`source`) and the `self` indicator that the Bash `store` line also carries. `tests/preview_store.rs` builds each fixture of the selector table twice at the same paths, runs the preview and `bin/git-locks store`, and requires identical lines, exit statuses and files; two rows run with `LC_ALL=C.UTF-8` and `LANGUAGE=de`, and with `git` and `mkdir` shims that answer in German unless `LC_ALL=C`. It also runs twenty concurrent initializers of one missing store and a creation in a caller environment with `GIT_DIR`, `GIT_INDEX_FILE`, global hooks and hook templates, calibrated against plain `git init`. `--nocapture` prints the table. One difference remains: `create_store` traps INT and TERM so its `EXIT` trap removes the `.git-locks.init.*` preparation, while an interrupted preview can leave it behind; nothing reads it as a store.

`claim` and `batch` are ported ([#150](https://github.com/git-stunts/locks/issues/150)). Each attempt reads one root and the lease clock afresh, checks the root's whole-store invariants (`validate_relations`), computes every expiry, draws a new acquisition ID in the Bash format (`<now>-<pid>-<two 15-bit draws>`), and plans with the crate's pure claim planner; a granted plan's record blobs are written with `hash-object -w` and the plan is published only over the root it was made against. The loop is the crate's `commit`, which every later preview writer reuses instead of copying it as the Bash reference does (git-stunts/locks#14): a moved root is re-read and replanned, at most 200 attempts in all (`RetryPolicy::REPLAN`, jittered 5 to 20 ms pauses in place of the reference's flat 10 ms, and no time bound), then refused with `{"event":"refused","reason":"transaction","detail":<Git's words>}` and exit 1. An unreadable root, a broken invariant or a hash Git cannot compute is `store-read`; a refused blob or publication, including a busy ref lock, is `store-write` at once, without another attempt. Refusals print the reference's `refused` lines (a held path with its `via`, `duplicate`, and `parent` with `cycle`, `descendants`, `holder`, `missing` or `expired`) for every record of a batch, publish nothing and exit 1. A root's stored paths hash in one `git hash-object --no-filters --stdin-paths` batch from a private directory under `TMPDIR` before the read gate, as `hash_paths` does, so an unwritable `TMPDIR` is `store-read`; every other input hashes through `git hash-object --stdin` once per invocation, as `path_ref` does. `GIT_LOCKS_PAUSE_AFTER_READ` and `GIT_LOCKS_PAUSE_BEFORE_COMMIT` pause as `test_gate` does; `GIT_LOCKS_TRACE` is accepted and not written. Unlike the reference, a refused claim writes no record blob. `tests/preview_claim.rs` builds each case's store twice through `bin/git-locks`, runs the step with the reference and the preview, and requires the same exit status and lines with record and acquisition IDs masked, the same `list`, and a clean reference `doctor`; it also checks the catalogue's refused names leave the root and the object directory untouched, that the reference shows, extends and releases a preview reservation with its acquisition ID unchanged, ten concurrent claims of one path, and a read-only object directory. `tests/commit.rs` drives the loop with a fake store, backend and clock.

`sem create`, `acquire`, `release`, `show`, `list` and `delete` are ported ([#149](https://github.com/git-stunts/locks/issues/149)). Each runs through `commit` with the semaphore planners of `src/semaphore.rs`: every attempt reads one root and the lease clock afresh, checks the root's whole-store invariants, and plans against that root, so capacity is counted over the live slots of the root the publication replaces. `acquire` computes its expiry and draws a new acquisition ID each attempt, and every writer draws a new generation token in the `gen_blob` format (`<now> <pid> <two 15-bit draws>`). `show` and `list` take the same read and checks, publish nothing, and print `remaining` through the predicates module's `remaining`; `list` prints one `show` line per `sem/<name>/meta` entry in entry order. The lines and exit statuses are the reference's: `created`, `acquired`, `released`, `nothing` (with `superseded` when a `--record` or `--acquisition` guard does not match, each checked against its own field) and `deleted` on stdout, exit 0; `missing` and the `exists`, `capacity` and `live` refusals on stderr, exit 1; and `transaction`, `store-read` and `store-write` as for `claim`. The semaphore name grammar is checked by the parser before any store is selected. `sem acquire --wait` with a positive wait is refused with `sem acquire --wait is not available in this preview; use bin/git-locks`, exit 2, before the store is selected, until the shared acquire-and-wait primitive lands ([#14](https://github.com/git-stunts/locks/issues/14)); `--wait 0`, one attempt, runs. `tests/preview_sem.rs` builds each case's store twice through `bin/git-locks`, runs the step with the reference and the preview, and requires the same exit status and lines with record and acquisition IDs masked, the same root entries, the same reference `sem list`, and a clean reference `doctor`. It also checks canonical capacities at both ends of the range, that `sem create` and `sem show` agree on every catalogue name, that a slot acquired by either implementation is released by the other under its guards and a mismatched guard is `superseded` in both, a TTL window on a capacity-3 semaphore at fixed clocks (git-stunts/locks#77), three rounds of ten concurrent acquirers of a capacity-2 semaphore with preview and reference processes mixed, a malformed slot record and a semaphore whose metadata is missing while slots remain (`store-read` from every verb), and the refused `--wait`.

`make rust-test` and `make rust-dev` build and test it with the crate: unit tests of the parser, the grammar, the `batch` record reader, the environment checks and the emitter, a deterministic generated-argument property test, and `tests/preview_cli.rs`, which runs the binary beside `bin/git-locks`. To run the Python contract suites against it, build a Linux binary in the guarded runner, export it, copy it into the checkout as an untracked file and run the suites in the Docker worker with `LOCKS_TEST_CANDIDATE` set ([testing](testing.md#candidate-executable)):

```sh
~/git/devcontainers/bin/devrun locks . --commit HEAD --export git-locks-preview --out /tmp/preview -- \
  bash -c 'triple="$(rustc -vV | sed -n "s/^host: //p")"; RUSTFLAGS="-C target-feature=+crt-static" cargo build --locked --release --bin git-locks-preview --target "$triple"; cp "/target/$triple/release/git-locks-preview" /scratch/out/'
mkdir preview-candidate   # not ignored, so the worker's source copy includes it; never commit it
install -m 0755 /tmp/preview/git-locks-preview preview-candidate/git-locks-preview
python3 scripts/docker-run.py env LOCKS_TEST_CANDIDATE=/work/source/preview-candidate/git-locks-preview python3 test/input-contract.py
rm -r preview-candidate
```

The static link lets the binary built in the `rust-dev` image run in the test worker's older C library.

The other suites use commands the preview does not run yet, so run them with a router as the candidate: an untracked `preview-candidate/router` beside the binary that sends `claim`, `batch` and `sem` to the preview, except a `sem` invocation that names `--wait`, and every other command, fixture setup and cleanup included, to the Bash reference:

```sh
#!/usr/bin/env bash
here="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
case "${1:-} $*" in
  "sem "*" --wait "*) exec "${here}/../bin/git-locks" "$@" ;;
  "claim "* | "batch "* | "sem "*) exec "${here}/git-locks-preview" "$@" ;;
  *) exec "${here}/../bin/git-locks" "$@" ;;
esac
```

Then run a suite with `LOCKS_TEST_CANDIDATE=/work/source/preview-candidate/router`, for example `python3 scripts/docker-run.py env LOCKS_TEST_CANDIDATE=/work/source/preview-candidate/router bash test/test.sh`.

CI runs the same `make rust-container` in the `rust-core` job, in the `rust` base image digest that `flyingrobots/rust-dev:1.96.0` is built from, with `CARGO_TARGET_DIR` set to a temporary directory. Change the toolchain pin, the image tag in the commands above and that digest together.

## State and concurrency checks

The [state protocol](state-protocol.md#bounds-and-evidence) lists the current publication checks and their limits.
The ordinary suite includes the observation study and its calibration against deliberately broken publication.
A separate study run preserves its receipts under a new output directory:

```sh
make study-observation OBSERVATION_OUT=/work/artifacts/fresh-study
```

The study returns failure when its oracle detects a violated invariant.
Historical [per-ref counterexamples](studies/membership-observation/README.md) remain as evidence of the old design's defects.
They do not describe the current implementation.
Passing tests establish the covered cases, not a proof for every possible execution.

## Releases and installation

`VERSION` in `lib/000-prelude.sh` supplies the version in the built script.
For a release:

1. Update `VERSION`.
2. Run `make build`.
3. Add that version's section to `CHANGELOG.md`.
4. Pass the required checks and merge the change.

After successful checks on `main`, the [release job](../.github/workflows/ci.yml) checks for an existing tag or release.
For a new version, it creates an annotated `v<version>` tag and a GitHub release.
The release uses the changelog section and attaches the script and schema.
An existing version causes no new release.

`make install` copies the committed script to `$(PREFIX)/bin/git-locks`; the default prefix is `~/.local`.
It does not build or install a symlink.
Install a reviewed checkout or release, then repeat installation when you intend to upgrade.
A development symlink exposes every uncommitted edit to all consumers.

## Lessons from earlier versions

These incidents explain several current constraints:

- A linked worktree exported `GIT_DIR` to a pre-push hook. Test repository initialization then targeted the real repository.
  The hooks now remove inherited Git variables; the current runner also isolates Git metadata.
- Early snapshot code loaded state inside command substitutions. Subshells discarded cached data and increased Git process counts.
  Helpers now preserve snapshot state in their caller.
- Review of 0.2.1 found failed reads reported as free, conflicting transaction plans, incomplete family checks, unsafe release identity, and invalid JSON.
  Regression cases informed the identity, error, and family contracts in [usage](usage.md).
- A development symlink exposed an incomplete refactor to another project's hook in 2026.
  Installation now copies a snapshot.
- The old per-ref protocol could combine a new generation with incomplete membership.
  The current protocol reads one immutable tree and conditionally publishes its successor through one ref.

See [CHANGELOG](../CHANGELOG.md), the [observation study](studies/membership-observation/README.md), and the [audit reports](audit/) for historical context.

## Command help

Edit command synopses only in `sub_usage_text` in `lib/000-prelude.sh`. The build derives the executable header and full usage from these literal strings. Keep the command reference in `docs/usage.md` in sync; `test/help-synopses.py` compares it with public help. Keep the synopses in [`docs/contract.md`](contract.md) in sync too; `test/input-contract.py` compares them with the full usage. Run the build and tests through the Docker runner, and commit the generated executable.
