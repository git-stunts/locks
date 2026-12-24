# Commands and usage

git-locks provides advisory reservations. Every worker must use the same store, acquire before work, and stop or renew before expiry.
Start with the [README](../README.md) for installation and a command wrapper.

## Paths and stores

Run commands from the subject repository's root. Path keys are lexical, repo-relative names; they do not identify filesystem objects.

| Input | Meaning |
| --- | --- |
| `src/main.sh` | One path. |
| `src/` | Every path below `src/`. A live child path also blocks this prefix. |
| `src` | The directory entry itself; distinct from `src/`. |
| `./src//./main.sh` | Normalizes to `src/main.sh`. |
| Absolute paths or `..` segments | Refused. |
| Literal `*`, `?`, or brackets | Ordinary characters, not patterns. Quote them to prevent shell expansion. |

Paths must be valid UTF-8. They can contain spaces but cannot contain newlines. Case, Unicode composition, symlinks, and hard links do not normalize to one key.
All workers must agree on names, even when two names address the same file.

Holder names, notes, acquisition guards, batch input, and the selected store pathname must also be valid UTF-8. Malformed text is refused with exit 2 before any reservation is published. Existing authority records with malformed UTF-8 block ordinary operations; `doctor` reports the invalid records without changing them. It reports a stray path index only when the owning record can be decoded; an unreadable path list is not evidence of a stray entry. Error output replaces each invalid diagnostic byte with U+FFFD, so external errors still form valid JSON. Reservation keys are never repaired or replaced. A wrapped program keeps control of its own arguments and output.

Batch input must not contain NUL bytes. A bad batch fails with exit 2 before any reservation is written. Stored records with NUL bytes block all state reads, including `doctor`, with a structured `store-read` error. The CLI never removes NUL bytes to make a record valid. Wrapped programs retain control of their binary input and output.

The default store is a separate bare repository under `~/.git-stunts/locks`.
The subject repository's common directory determines its store; linked worktrees share it.
Project refs remain separate from lock state.

```sh
git locks store
```

`GIT_LOCKS_STORE` or Git configuration `locks.store` can select another store.
An explicit shared store lets different repositories coordinate named resources.
Relative overrides use a shared repository anchor. See [store selection and initialization](store-initialization.md) before changing an existing configuration.

`git locks store` prints one line, `{"store":"<absolute path>","source":"env|config|default","self":true|false}`. `source` names the selector that chose the store: `env` for a nonempty `GIT_LOCKS_STORE`, `config` for a nonempty `locks.store`, and `default` for the per-user default store. `self` is true exactly when the store path is the same text as the subject repository's common Git directory as Git reports it: `self` mode, that absolute path, or a relative selector such as `locks.store=.git`. In a bare subject, an alias such as a symbolic link or `subject.git/.` reports `false`; in a non-bare subject such an alias is refused as not bare (`store-read`). Neither field says whether other users coordinate through the store: two users whose `source` is `default` each have their own store, and only an explicitly shared path coordinates them.

## Identity, renewal, and release

A reservation has three identifiers:

| Identifier | Meaning |
| --- | --- |
| `job` | A caller-selected name. A later claim can reuse it. |
| `acquisition` | One reservation lifetime. Renewal preserves it. |
| `record` | The stored version. It changes when record contents change. |

Use a unique job name for each concurrent operation. Capture the `acquisition` from its successful claim receipt.
Use that identifier for renewal and release, so an old worker cannot change a replacement reservation.

```sh
git locks claim --job report-1 --holder alice --ttl 300 \
  --note 'update the report' notes/report.md notes/index.md
# Save the acquisition value from the claimed JSON object.
git locks extend --job report-1 --ttl 600 --acquisition '<saved-acquisition>'
git locks release --job report-1 --acquisition '<saved-acquisition>'
```

A claim acquires all requested paths together, or none.
A refusal names the conflicting holder, job, expiry, and note when present.
`check` reports an observation; another worker can claim immediately afterward.

An acquisition expires when the current time reaches `expires`.
`extend` refuses an expired or replaced acquisition. It sets expiry to the current time plus TTL, which can shorten an existing deadline.
Without `--acquisition`, renewal addresses whichever live reservation currently has that job name.
`release --record` requires one exact version and can become stale after renewal.
An explicit `--acquisition` must be a nonempty UTF-8 line. Empty or multiline guards return exit 2 without releasing any jobs or semaphore slots.
For path and semaphore releases, every supplied guard must match its own field, in either option order.
`--record` compares the current record OID. `--acquisition` compares the acquisition identifier; a record OID cannot substitute for it.
A mismatch returns `nothing` with reason `superseded` and changes no reservation.
An unguarded release addresses the current job. Holder names do not authenticate callers.
`--record` and `--acquisition` guard releases only: `sem acquire` refuses either option with exit 2 before it reads the semaphore, so an acquire never refreshes a slot on the strength of a guard.
See [time and integer boundaries](time.md).

## Command wrappers

```text
git locks with --job <id> --holder <name> [--existing-store <path>] [--ttl <s>] [--wait <s>]
  [--sem <name[*count]>]... [--parent <id>] [--note <text>] [<path>...] -- <command>...
```

Put the actual command on one shell line, or use shell continuation characters.
`with` acquires all paths and all named semaphore slots in one publication. Repeat `--sem` for distinct names and append `*COUNT` to request multiple slots.
A live job or slot with the same name causes refusal. The wrapper checks ownership before it starts the command.

`--existing-store <path>` requires an absolute path to the standalone bare repository already open as the process's current directory. In this mode Git Locks skips store discovery and initialization. It starts store operations from the inherited directory. On Linux, a Git ref update stays in the opened directory even when another repository takes its path during the update. On macOS that protection is partial and untested, so do not move the store while a client is running. The wrapped command inherits the same working directory. The mode requires Git's `files` ref storage and refuses linked Git metadata and alternate object stores that can redirect operations outside the opened directory.

Git Locks checks the path before publication and just before the command starts. A mismatch detected before launch prevents the command from running. A move that races a store update can briefly leave a reservation in the original directory. Git Locks attempts exact cleanup there and reports exit 125 for a mismatch detected after admission. A signal retains its usual exit status. The wrapper uses private scratch under `/tmp` in this mode. The wrapped command still receives the caller's `TMPDIR`.

Freeze admissions and drain every client before renaming or replacing a store. A move can interrupt cleanup, and a reservation whose cleanup failed lasts until it expires. Git retains absolute lockfile paths after preparing a ref update. On Linux, Git Locks names the store `/proc/self/cwd`, so those paths follow the opened directory. A Linux system without `/proc` mounted has no such protection. On macOS it offers Git a `/.vol/<device>/<inode>` prefix instead. That narrows the race but does not close it: both Git and the kernel look the directory up by pathname for a moment, and a replacement that lands then can receive the update. The macOS form has not been tested.

What `--existing-store` protects if another repository takes the store's path while a ref update is running:

| Platform | Does the replacement keep its refs? | Evidence |
| --- | --- | --- |
| Linux with `/proc` mounted | Yes | [`test/with-existing-store.py`](../test/with-existing-store.py), in the guarded Docker worker |
| Linux without `/proc` | Not guaranteed | None |
| macOS | Not guaranteed; the race is narrower than without the option | None: untested |

Git Locks does not detect or warn about the last two. A store that stays where it is while clients run needs none of this. [Git Locks #200](https://github.com/git-stunts/locks/issues/200) stays open for macOS.

`--wait N` keeps retrying a refused admission once a second until the deadline, N seconds after the command checked its arguments, which it does before it reads the store: the first attempt always runs to its end, and no later attempt or replan starts in a second past the deadline. Each admission publication has a 10-second Git budget; a publication terminated at it is a `store-write` error with exit 2 ([Time](time.md#waiting)). A failed attempt holds no partial reservation. [Deadline tracking](https://github.com/git-stunts/locks/issues/151)
Without it, refusal exits immediately and the command does not start.

The command retains stdin, stdout, and stderr. git-locks sends its lifecycle JSON to stderr.
After the command exits, the wrapper attempts release using its acquisition identity.
Healthy cleanup preserves the command's status. Lost ownership or failed lifecycle checks return 125 with a diagnostic.

INT and TERM reach the command's process group. After two seconds, the wrapper kills any remaining group members and attempts cleanup.
Cancellation returns 130 or 143, including when cleanup also fails.
Ordinary background descendants must not outlive the command. Detached process groups require separate supervision.
SIGKILL or store failures can prevent cleanup.

**The wrapper neither renews automatically nor terminates work at TTL expiry.**
Another worker can acquire after expiry while the first command still runs.
Keep work that holds semaphore slots within its TTL. For path reservations, use a deadline below TTL or guarded renewal with a supervisor that stops work when renewal fails.
No reservation can undo writes after ownership loss. See [wrapper lifetime](wrapper-lifetime.md) for the complete boundary.

## Families and batches

`claim --parent <job>` creates a child reservation under a live parent with the same holder.
Leave `--parent` out for a reservation without a parent: an empty value, `--parent ''`, is an invalid name under the [contract](contract.md#key-grammar), although the Bash reference still reads it as no parent until the Rust cutover ([migration guide](rust-cutover-migration.md#an-empty---parent-is-a-usage-error)).
A parent's release or removal through expiry also removes its descendants in the same publication.
Children keep their own expiry; they do not inherit the parent's expiry.
A parent's expiry ends the family's authority.
The state comparison detects data changes, but does not recheck the clock at publication.

`claim` and `batch` refuse replacement of a job that has stored descendants, including expired descendants.
Use `extend` to renew a parent without changing its acquisition.
Release or sweep descendants before replacement, or release the parent to end the entire family.
A leaf can be replaced or moved under another live parent with the same holder.
Self-parenting and cycles cause refusal.

These rules also apply within a batch.
Replacing a leaf before adding its child is allowed. Adding a child before replacing its parent is refused.
A batch cannot replace a parent with existing descendants, even if it also replaces those descendants.

`batch` reads records from stdin. Separate records with a blank line:

```text
job: chapter-1
holder: alice
ttl: 300
paths:
notes/chapter-1.md

job: chapter-2
holder: alice
ttl: 300
paths:
notes/chapter-2.md
```

Pass this input to `git locks batch`. Optional `parent:` and `note:` fields precede `paths:`.
All claims publish together, or none.
Refusals for cycles or stored descendants use `reason: parent` and `detail: cycle` or `detail: descendants`.

## Semaphores

A semaphore limits concurrent reservations with a fixed number of slots.
All workers must use the same store and semaphore name.

```sh
git locks sem create gpu --capacity 2
git locks with --sem gpu --job "gpu-$$" --holder "${USER:-worker}" \
  --ttl 60 --wait 10 -- sh -c 'printf "%s\n" "slot acquired"'
git locks sem show gpu
```

This example holds one slot for its command.
A capacity-two semaphore admits at most two live slots in its state.
It does not limit CPU, memory, disk, or request rate, and it cannot stop work after expiry.

A semaphore and a path with the same name are separate resources.
Workers must agree on one admission method for a shared resource.
`with` can acquire both a slot and paths together when the command needs both.

## Maintenance

Before Bash authorizes Git to launch, cancellation removes only its private anchor. Once Git can launch, cancelling maintenance sends one TERM to the GC process group and allows a bounded interval for its members to finish. The CLI sends SIGKILL to the group if a helper remains, including one started after the broadcast, or if it cannot inspect the group. After SIGKILL it waits until inspection shows no live group member. If inspection fails, the error also says that exit could not be confirmed. Each `ps` or `pgrep` gets three seconds to answer. If the first one stalls, the group still receives TERM, and a second stall sends SIGKILL. Slow but working inspectors end the interval after about ten seconds. It removes the temporary GC diagnostic file and reports the reason for escalation in its cancellation error. If the private anchor is killed instead, the CLI waits for Git and its helpers to exit before it reports the failure.

No command prunes the store by itself: every publication writes a new root tree, and the previous root and every compare-and-swap candidate that lost become unreachable objects that stay until you maintain the store. `git locks store --objects` reports the loose, packed and unreachable object counts and the size in KiB; when they grow past what you accept, maintain the store. The Bash implementation requires a writable temporary directory for object counting (`TMPDIR`, or `/tmp` by default).

```sh
# Stop every client first: workers, `with` wrappers and their cleanup, and anything that retries later.
git locks store --objects
git locks gc --offline
```

`--offline` is your assertion that no client is running; the tool cannot detect one. Before any write, `gc` refuses self mode (it would prune the project's own objects), any `*.lock` file in the store (run `git locks recover --offline --backup <dir>` for it), a store that cannot be read or holds an entry or record schema this client does not know (`store-read`), a store `doctor` does not call healthy, and a filesystem with less free space than the objects use. It then retires each `dirs/` entry whose record no other entry of the root names, in one publication against the root it read, runs `git gc --prune=now`, checks the result with `doctor`, and prints one `maintained` line with the counts before and after. It also refuses a store that holds any ref outside `refs/locks/`, such as a project repository selected by path, because only a dedicated store is the tool's to prune, and a store whose `objects` directory, or a directory in it, is a symbolic link or that has object alternates configured. A failure, including SIGTERM, exits 2 with one error line and leaves a store `doctor` reads. If the error says `maintenance growth bound failed`, first remove what retains the extra objects (a reflog, a kept pack or a store-local `gc.*` setting); running `gc` again without that fails the same way. Otherwise run `gc --offline` again, or, if it now refuses a lock file that the interrupted `git gc` left, `recover --offline --backup <dir>` first. After it, a store the tool wrote holds exactly the objects its root reaches, at most `5 + 4S + L + D` for S semaphores, L records and D directory entries ([storage lifecycle](decisions/storage-lifecycle.md#growth-bound)).

## Command reference

Reservation commands support `--help`. Use `git locks help` for the full command list. Help also uses JSON Lines.
The tables summarize syntax; the sections above explain lifetime and identity conditions.
The [public input contract](contract.md) states which names, option values and arguments are accepted, the diagnostic each rejection produces, the version and upgrade policy, and where the Bash reference deliberately differs.

| Command | Result |
| --- | --- |
| `claim --job <id> --holder <name> [--ttl <s>] [--parent <id>] [--note <text>] <path>...` | Acquire every path, or none. Reuse can replace the job unless it has stored descendants. |
| `check <path>...` | Report each path as free or held. |
| `list [--no-init]` | Report all reservations, including expired ones. With `--no-init`, report a missing store without creating it. |
| `show --job <id>` | Report one reservation and its remaining lifetime. |
| `ttl --job <id>` | Report expiry and remaining seconds. |
| `extend --job <id> --ttl <s> [--acquisition <id>]` | Renew a live reservation. In the Bash reference, guarded renewal updates its paths and semaphore slots together. A superseded or expired slot refuses the whole renewal. The `extended` reply lists renewed semaphore names in `semaphores` when slots were renewed. |
| `release --job <id> [--record <oid>] [--acquisition <id>] [--job <id>...]` | Release jobs and descendants. Conditions apply to the preceding job; both must match if both are supplied. |
| `batch < records` | Acquire the input records together, or none. |
| `with --job <id> --holder <name> [--existing-store <path>] [--ttl <s>] [--wait <s>] [--sem <name[*count]>]... [--parent <id>] [--note <text>] [<path>...] -- <command>...` | Acquire, run, and attempt release. See the wrapper syntax above. The Rust preview also takes `--renew` (TTL at least 3): it renews every member while the command runs and stops the command when one is lost ([wrapper lifetime](wrapper-lifetime.md#renewal-with---renew)); the Bash reference refuses it. |
| `sweep` | Remove expired path reservations and their descendants. Expired semaphore slots stay until a later `sem acquire` or `sem release` on that semaphore evicts them. An expired lock that was removed or replaced before sweep could delete it, or whose deletion kept losing to concurrent writers, is reported as `skipped` on stderr; sweep still exits 0. |
| `store [--objects]` | Report the resolved store location, the selector that chose it (`source`), and whether it is the subject's own Git directory (`self`). With `--objects`, also report its loose, packed and unreachable object counts and its size in KiB, the basis for deciding when to maintain it. |
| `doctor` | Check one snapshot without repair. Report findings and the inspected basis. List impediments to writing the store (Git lock files, directories the caller cannot write, executable hooks) in `operational`; they do not change `healthy` or the exit status. See [diagnosis](state-integrity.md#diagnosis-and-recovery). |
| `migrate --offline` | Import legacy state after all old clients stop. See the [upgrade procedure](state-protocol.md#upgrade). |
| `recover --offline --backup <dir>` | After every client stops, repair the damage that grants nothing (expired malformed records, the path index, stale lock files) and refuse the rest without writing. It first copies the store to the new directory `<dir>` and writes `<dir>.receipt.json`. See [offline recovery](state-integrity.md#offline-recovery). |
| `gc --offline` | After every client stops, reclaim the objects the [storage lifecycle](decisions/storage-lifecycle.md) does not retain in a dedicated store: retire the `dirs/` entries that alone keep a record, then run `git gc --prune=now`. Refuses self mode, any ref outside `refs/locks/`, a linked object directory or configured alternates, a lock file, an unreadable or unhealthy store and too little free space before any write. See [maintenance](#maintenance). |
| `version`, `schema`, `help` | Report version, output schema, or usage. |

| Semaphore command | Result |
| --- | --- |
| `sem create <name> --capacity <n>` | Create a semaphore. Refuse an existing name. |
| `sem acquire <name> --job <id> --holder <name> [--ttl <s>] [--wait <s>]` | Acquire a slot. Reuse refreshes that job's slot. The release guards `--record` and `--acquisition` are refused with exit 2. |
| `sem release <name> --job <id> [--record <oid>] [--acquisition <id>]` | Release a slot, subject to the supplied identity conditions. |
| `sem show <name>`, `sem list` | Report capacity and live slots. |
| `sem delete <name>` | Delete a semaphore with no live slots. |

Each of `sem create`, `acquire`, `release`, `show` and `delete` accepts only the options its row lists. Any other of the `sem` options (`--job`, `--holder`, `--ttl`, `--wait`, `--capacity`, `--record`, `--acquisition`), such as `--ttl` on `sem create` or `--holder` on `sem release`, is a usage error: exit 2 and one error line naming the option, before the semaphore is read or any reservation is written. An unrecognized option, or any argument to `sem list`, prints the general usage object and exits 2.

## Output and errors

git-locks writes one JSON object per line. Ordinary results use stdout; refusals and errors use stderr.
For `with`, lifecycle output uses stderr and the command owns stdout.
There is no plain-text mode.

[`schema/git-locks.schema.json`](../schema/git-locks.schema.json) defines the output with JSON Schema 2020-12.
`git locks schema` prints the same document on one line.
The tests compare both documents and validate the output cases they exercise.
Every line shape in the schema has a `title`, and its `x-stream` and `x-exit` annotations name, for each command that prints it, the stream it uses and the exit statuses that command can end with. `test/output-contract.py` runs a fixture for every line shape, field and outcome against `bin/git-locks` and fails when the executable emits, omits or routes a line differently.
A consumer can pin the schema at a tagged commit.

| Exit | Meaning |
| --- | --- |
| 0 | Success; `check` found every requested path free. |
| 1 | Refusal, a held path, a missing requested item, or doctor findings, depending on the command. |
| 2 | Invalid input or a store/clock operation failure. |
| 125 | Wrapper ownership loss or a failed lifecycle check. |
| 130 | Wrapper cancellation through INT. |
| 143 | Wrapper cancellation through TERM. |

After healthy cleanup, `with` returns its command's status. That status can also be one of the values above.
Inspect JSON diagnostics to distinguish wrapper failures from command failures.
A guarded release of a superseded acquisition reports `event: nothing`, `reason: superseded`, and exits 0.

Read failures never mean a free path. Permanent write failures return errors instead of indefinite retries.
A persistent Git ref lock causes an error; git-locks does not delete it.
See [store errors](store-errors.md) and [state integrity and recovery](state-integrity.md).

Job IDs, parent IDs and semaphore names match `[A-Za-z0-9][A-Za-z0-9._-]*`, with no length limit; case is significant. See the [key grammar](contract.md#key-grammar).
Holder names and notes contain one line; JSON output escapes control characters.
TTL is a positive decimal integer; wait duration can be zero. Leading zeros do not mean octal.
Expiry, wait deadlines, capacity, and clock values must fit `0..9223372036854775807`; capacity must be positive.
See [numeric boundaries](time.md) for overflow checks and test-only clock controls.

### Output by event

The table lists each event once. Output with no `event` field uses its schema shape title, such as `check` or `lock`. When an event has several shapes, the row names each shape.
`*` is the fallback route for commands without their own annotation. `command` is the exit status of the command run by `with` after healthy cleanup.

| Event or shape | Command, stream and exit status |
| --- | --- |
| `acquired` | `sem acquire`: stdout (0); `with`: stderr (command, 125, 130, 143) |
| `check` | `check`: stdout (0, 1) |
| `claimed` | `claim`, `batch`: stdout (0); `with`: stderr (command, 125, 130, 143) |
| `created` | `sem create`: stdout (0) |
| `deleted` | `sem delete`: stdout (0) |
| `doctor` | `doctor`: stdout (0, 1) |
| `error` | `error/exit-2` — `*`: stderr (2); `with`: stderr (2, 125, 130, 143)<br>`error/failed` — `*`: stderr (1); `with`: stderr (1, 125, 130, 143) |
| `extended` | `extend`: stdout (0) |
| `finding` | `doctor`: stdout (1) |
| `lock` | `list`, `show`: stdout (0) |
| `lost` | `with`: stderr (125, 130, 143) |
| `maintained` | `gc`: stdout (0) |
| `migrated` | `migrate`: stdout (0) |
| `missing` | `missing/job` — `show`, `ttl`, `extend`: stderr (1)<br>`missing/semaphore` — `sem acquire`, `sem release`, `sem show`, `sem delete`: stderr (1); `with`: stderr (1, 125, 130, 143) |
| `nothing` | `nothing/path` — `release`: stdout (0)<br>`nothing/semaphore` — `sem release`: stdout (0) |
| `recovery` | `recovery/clean` — `recover`: stdout (0)<br>`recovery/receipt` — `recover`: stdout (0, 1, 2) |
| `refused` | `refused/path` — `claim`, `batch`, `with`: stderr (1)<br>`refused/transaction` — `claim`, `batch`, `release`, `extend`, `sem create`, `sem acquire`, `sem release`, `sem delete`: stderr (1); `with`: stderr (1, 125, 130, 143)<br>`refused/parent` — `claim`, `batch`, `with`: stderr (1)<br>`refused/duplicate` — `batch`: stderr (1)<br>`refused/capacity` — `sem acquire`, `with`: stderr (1)<br>`refused/exists` — `sem create`: stderr (1)<br>`refused/live` — `sem delete`: stderr (1)<br>`refused/renewal` — `extend`: stderr (1)<br>`refused/active` — `with`: stderr (1)<br>`refused/recovery` — `recover`: stderr (1) |
| `released` | `released/path` — `release`: stdout (0); `with`: stderr (command, 125, 130, 143)<br>`released/semaphore` — `sem release`: stdout (0); `with`: stderr (command, 125, 130, 143) |
| `sem` | `sem show`, `sem list`: stdout (0) |
| `skipped` | `sweep`: stderr (0, 1, 2) |
| `store-missing` | `list`, `recover`, `gc`: stderr (1) |
| `store` | `store`: stdout (0) |
| `swept` | `sweep`: stdout (0, 1, 2) |
| `ttl` | `ttl`: stdout (0) |
| `usage` | `help`: stdout (0); `*`: stderr (2) |
| `version` | `version`: stdout (0) |
| `with-failed` | `with`: stderr (125, 130, 143) |

## More examples and design

The [cooperating-worker example](../examples/cooperating-workers/README.md) exercises conflict, unrelated work, renewal, failure, and expiry in an isolated store.
Its controlled results do not establish external adoption or correctness for every execution.

The [state protocol](state-protocol.md) explains atomic publication through one Git ref.
The [trust boundary](store-trust.md) explains Git configuration isolation and disabled store hooks.
Historical performance measurements describe the old per-ref layout; they do not measure the current state-tree implementation.
See the [benchmark protocol](benchmarks/directory-tokens.md) before interpreting those results.
