---
schema: "git-locks-decision/1"
id: "offline-recovery"
status: "accepted"
decider: "James Ross"
decided: "on merge"
task: "GL-009"
issue: "https://github.com/git-stunts/locks/issues/61"
created: "2026-12-04"
baseline_commit: "60f73240d5f5bd46b995c658e88323fd696b2e52"
---

# Offline recovery for damaged lock stores

## Decision

James Ross decides this record. The merge that adds this file is the acceptance, and the merge date is the decision date. Until then it is a proposal.

1. **One rule for every repair.** An offline repair may only make changes that an ordinary command could make on a healthy store, and it never changes who holds a live reservation. In practice it removes reservations that have already expired, rebuilds the path index from job records that are valid and do not conflict, and removes stale Git lock files. It never creates, extends, re-owns or merges a reservation, and it never picks a winner.
2. **Outcomes by damage class.** Each class is either `repair` or `refuse`; see the [class table](#damage-classes). A store with any `refuse` finding is refused as a whole: the procedure writes nothing, not even the repairs it could make.
3. **The legacy record without `acquisition`** is option **(b): an offline repair can remove it**, but only once it has expired, which is what `sweep` would have done if it could read the record. A live legacy record is refused until it expires. In a legacy per-ref store, the only place a supported upgrade can leave such a record, the existing upgrade step "repair with the old client" is that repair: a 0.3.1 to 0.7.x client sweeps or releases the lock record, or releases the semaphore slot, then `git locks migrate --offline` runs. A probe confirmed the lock-record route at the baseline; the slot route comes from reading the `v0.7.0` source ([evidence](#evidence-and-limits)).
4. **Preconditions before any write.** The operator asserts that every client has stopped. The procedure makes and verifies a byte-preserving backup in a new directory the operator names, and writes a receipt beside it, before it changes anything in the store. It publishes with a compare-and-swap against the root it read. See [preconditions](#preconditions-for-a-destructive-step).
5. **Ambiguous ownership is refused.** If two candidate owners exist for one path, prefix or slot, or a reservation's holder cannot be determined, the procedure refuses and names the class. No winner is inferred.
6. **Restore is manual and checked.** Restoring a backup replaces the whole store with all clients stopped. It must be version-compatible, and it is not finished until `git locks doctor` reports the store healthy and a guarded claim, extend and release succeed. Rollback can erase or resurrect reservations; see [restore and rollback](#restore-and-rollback).

The Bash reference implements this procedure on `main` ([#142](https://github.com/git-stunts/locks/issues/142)), and the Rust preview implements it as well ([#297](https://github.com/git-stunts/locks/issues/297)). The [operator instructions](../state-integrity.md#offline-recovery) explain how to run it. Ordinary commands continue to fail closed on malformed authority.

## Why

At the baseline every command validates the whole snapshot before it reports or writes anything. One damaged entry therefore makes every ordinary command, including `release` and `sweep`, exit 2 with `store-read` ([state integrity](../state-integrity.md), [snapshot](../../lib/050-the-snapshot.sh), [record validation](../../lib/055-record-validation.sh)). That fail-closed reader is what stops a damaged store from showing a held path as free, and this record keeps it. The cost is that damage which nothing could ever have granted, such as an expired record that `sweep` can no longer parse, still takes down the whole store. At that baseline, intervention required a hand-written `git update-ref -d` or a hand-built tree.

The issue offered four options. Each has a consequence:

| Option | Consequence |
| --- | --- |
| Explicit offline repair for named classes | Operators get a supported path for damage that grants nothing and does not need guessing. git-stunts/locks#142 must build and rehearse each class. **Chosen** for the classes marked `repair`. |
| Backup restore with an authority-loss assessment | Simple, but it can drop live reservations or bring back released ones. **Chosen** only as a manual operation with a stated verification and a list of what it cannot promise, never as an automatic repair. |
| Refuse and require operator reconciliation | No new code, but operators keep the manual `update-ref -d` path that #61 calls an outage. **Chosen** only where a repair would have to guess an owner or rebuild data that is gone. |
| Tolerate legacy records in the reader | Rejected; see [the legacy record](#the-legacy-record-without-acquisition). |

## Damage classes

The classes below use the findings `git locks doctor` reports. A finding that matches no class is refused.

| Class | Doctor evidence at the baseline | Outcome | Reason |
| --- | --- | --- | --- |
| Malformed record: a lock record under `jobs/` or `paths/`, or a slot record under `sem/<name>/slots/`, that fails record validation. This includes a record written by 0.3.0 or earlier without `acquisition`, and one written by 0.2.x or earlier without `family` either. | `record-decodes` for a lock record, `sem-record` for a slot. A record with a NUL byte makes `doctor` itself exit 2. | `repair` when the record has expired; `refuse` otherwise | An expired reservation grants nothing, and `sweep` would remove it if it could read it, so removing it changes no live authority. A live record, or one whose expiry cannot be read, may still be someone's reservation, and the procedure cannot tell. |
| Missing object: the root, a subtree, or a blob the root names cannot be read | No finding: `doctor` exits 2 with `store-read` | `refuse` | The missing content would say who held what and until when. Nothing in the store can rebuild it, and treating it as free could grant a conflicting reservation. The only recovery is a [restore](#restore-and-rollback) or [retiring the store](#when-the-procedure-refuses). |
| Path-index and job-record inconsistency: a `paths/` entry that is missing, points at the wrong record, or points at a record that no job entry names or that does not list the path | `path-ref-missing`, `path-ref-elsewhere`, `path-ref-orphan`, `path-ref-stray` | `repair`, with the ambiguity refusal | The job records are the authority and the path index is derived from them. If every valid, current job record is unambiguous, the index can be rebuilt without choosing between owners. The rebuild is refused whenever it would have to choose; see [index rebuild](#index-rebuild). |
| Incomplete legacy migration: per-record legacy refs alongside the root | No finding. Every command except `migrate`, `doctor` included, exits 2 with `legacy per-ref state: stop all writers, then run git locks migrate --offline`, the same message as a legacy store with no root. Only `migrate --offline`, which reads with legacy refs allowed, reaches `state root and legacy refs coexist; restore the store before use` ([snapshot](../../lib/050-the-snapshot.sh), [migration](../../lib/185-migrate.sh)). The procedure must therefore read with legacy refs allowed, as `migrate` does, to tell this class from a plain legacy store. | `refuse` | Migration creates the root and deletes every legacy ref in one `update-ref --stdin` transaction ([migration](../../lib/185-migrate.sh)). That transaction is atomic against other Git readers' view only as far as Git's ref backend makes it so; this record does not rely on a killed migration leaving one state or the other. Both can also exist when a 0.1.x or 0.2.x client wrote beside the root, or someone edited the store by hand ([storage lifecycle](storage-lifecycle.md#format-version)). In that case two authorities granted reservations independently, and which one counts is exactly the winner this record refuses to infer. The store cannot say which of these happened, so the whole class is refused. For an interrupted migration, the recovery is to restore the backup the [upgrade](../state-protocol.md#upgrade) requires and run the migration again. |
| Native lock residue: Git `*.lock` files left in the store | Not reported by `doctor` (git-stunts/locks#75). For `refs/locks/state.lock`, reads still work and writes exit 2 after six attempts ([store failures](../store-errors.md)). | `repair` for `*.lock` files under `refs/locks/`, and `packed-refs.lock` in a dedicated store; `refuse` for any other lock file | A lock file is not authority, and the root is intact. Removing it needs proof that its writer has stopped, and the offline assertion is that proof. In `self` mode, `packed-refs.lock` and other lock files outside `refs/locks/` may belong to the project's own Git, which the assertion does not cover. |
| Everything else: `unknown-ref` or an unknown state entry, `job-ref-name`, `path-overlap`, `parent-missing` (a child whose parent entry is gone may be live, and nothing says whether the parent was released), `parent-holder`, `family-cycle`, `sem-meta`, `sem-gen`, `sem-capacity`, a malformed semaphore `meta` record, a root that is not a tree or is a symbolic ref, and any finding no class covers | Those findings, or `store-read` | `refuse` | Each needs a value that cannot be derived (a capacity, a generation, a holder, an owner) or a choice between candidates. `parent-expired` is not damage: ordinary `sweep` removes the family. See [expired families](#expired-families). |

A legacy per-ref store with no root gets the existing `migrate --offline` diagnostic, including when its legacy entries cannot be read. The [upgrade](../state-protocol.md#upgrade) applies. A NUL byte in semaphore metadata or an opaque token is class `other`. The `malformed-record` class applies to unreadable reservation records.

### Removing an expired malformed record

A malformed record is repairable only when all of these hold. Otherwise the class is refused.

- Its bytes are valid UTF-8 with no NUL byte, and its header has exactly one `expires:` line whose value is a decimal integer at or before the procedure's clock. That is the only field the procedure reads from a malformed record. It never decodes the rest or guesses at it.
- For a lock record, its job name comes from the name of the `jobs/<job>` entry that holds it, not from its contents, and no other record names that job as `parent`. Removing a parent from under a stored child is a family change, and that class is refused. A malformed record that only `paths/` entries name has no job entry, and is handled as an orphan under the [index rebuild](#index-rebuild).
- It is not a semaphore `meta` record. A capacity cannot be expired, and no other value can stand in for it.

The repair removes every root entry whose object ID is that record, which covers its `jobs/` entry and every `paths/` entry that names it, so the paths are found without decoding them. `dirs/` entries are opaque tokens and stay where they are, as they do on ordinary release ([storage lifecycle](storage-lifecycle.md#retention)). Removing a slot record also writes a new generation token for its semaphore, as every ordinary semaphore transaction does ([semaphores](../../lib/170-semaphores.sh)).

### Index rebuild

The expected index comes from each `jobs/<job>` entry whose record validates and names `<job>`: one `paths/<hash>` entry for each stored path, naming that record. The procedure then compares it with the actual index:

- A missing entry is added.
- An entry that names a current job record which does not list that path (`path-ref-stray`, or `path-ref-elsewhere` when that other record does not list the path) is removed or pointed back at the record that does list it.
- An entry that names a record no job entry names (`path-ref-orphan`) is removed if that record has expired, judged as in the malformed-record rule. If the record is live, the class is refused: either the job was released and the index deletion was lost, or the job entry was lost and the reservation is real, and nothing in the store says which.
- If two current job records list the same path, or the rebuilt index would leave two live jobs with overlapping prefixes, the class is refused.

### Expired families

`doctor` reports `parent-expired` when a parent has expired while its child is still stored, and that finding makes it report `"healthy":false` ([doctor](../../lib/175-doctor.sh)). The store is nonetheless legal: expiry alone is allowed, and ordinary `sweep` removes the family ([state integrity](../state-integrity.md)). Wherever this record requires a healthy `doctor`, a result whose only findings are `parent-expired` also passes. The procedure treats such a store as having nothing to repair and leaves the family for `sweep`. It does not sweep on its own initiative.

## The legacy record without `acquisition`

Records written by 0.3.0 and earlier have no `acquisition` field, which 0.3.1 added ([CHANGELOG 0.3.1](../../CHANGELOG.md)). Records written by 0.2.x and earlier have no `family` either. Since 0.8.0 the validator rejects a record without an acquisition as `invalid acquisition` ([record validation](../../lib/055-record-validation.sh)). A supported upgrade cannot carry such a record into a root store: `migrate --offline` validates every legacy record first and refuses. The probe below shows that refusal; it reports `invalid acquisition` rather than the "repair with the old client" hint, because the snapshot validation fails before the migration's own doctor check runs. git-stunts/locks#206 fixed that order after the baseline: `migrate --offline` now runs doctor first and refuses such a record with the "repair with the old client" hint and a finding that names `invalid acquisition`, still writing nothing. Such a record therefore sits either in a legacy per-ref store waiting for the upgrade, or in a root store that someone edited by hand.

**Chosen: (b), removable by an offline repair once expired.**

- In a root store, git-stunts/locks#142's procedure removes it under the [malformed-record rule](#removing-an-expired-malformed-record).
- In a legacy per-ref store, the repair is the existing upgrade step. With every client stopped and a backup taken, a 0.3.1 to 0.7.x client removes it. For a lock record that is `git locks sweep` once the record has expired, or `git locks release --job <job>` once its holder confirms the job is finished. `sweep` and `release` do not touch semaphore slots, so for a slot record it is `git locks sem release <name> --job <job>`, once the slot has expired or its holder confirms it is finished. Then `git locks migrate --offline` and `git locks doctor` run with the current client. These old clients do not validate `acquisition`, and the probe shows a 0.7.0 client releasing and sweeping 0.3.0 lock records. The slot route is from static reading of `v0.7.0` only. The current client does not need to learn the per-ref write path.
- A live legacy record is never removed by the procedure. The operator waits for it to expire (its TTL bounds the wait), or, in a per-ref store, the holder releases it with an old client as above.

**Rejected: (a), tolerate it and default `acquisition` to the record object ID.** That weakens the validator for every command in order to admit records that only predate 0.3.1. It would also bring back the identity rule 0.3.1 removed: the object ID changes on every rewrite, so a guarded release by that ID stops matching after one `extend` ([CHANGELOG 0.3.1](../../CHANGELOG.md), [acquisition identifiers](acquisition-identifiers.md)). It is the live-ownership risk the issue names, because a stale pre-0.3.1 record would start counting as a live reservation. And it helps no store a supported upgrade can produce, because migration already refuses these records.

**Rejected: (c), refuse and document a manual procedure.** In a per-ref store, (c) and (b) are the same old-client steps. In a root store, (c) leaves the hand-written `update-ref -d` that #61 calls an outage, for damage that grants nothing and that `sweep` would have removed.

The `family` default in [record validation](../../lib/055-record-validation.sh) stays. Its comment now says that the default admits no legacy record, because a record without `family` also has no `acquisition` and still fails. This is a comment change only.

## Preconditions for a destructive step

A destructive step is any write to the store: a new object, a root publication, or deleting a lock file. Reading, classifying, refusing and reporting "nothing to repair" write nothing and need no backup.

**Stopped clients.** "Stopped" means what offline migration and pruning maintenance already mean ([upgrade](../state-protocol.md#upgrade), [storage lifecycle](storage-lifecycle.md#quiescence)): no process that could read or write the store is running on any host that uses it. That covers readers, every writer, `with` wrappers and their cleanup, semaphore users, schedulers and workers that could retry later, and every client version, including 0.1.x and 0.2.x. In `self` mode it also covers the project's own Git commands that update refs or pack them, including automatic and scheduled maintenance. The tool cannot prove any of this. The evidence is an explicit operator assertion on the command line, in the form git-stunts/locks#142 selects (`--offline`, as `migrate` uses). Without it the procedure refuses before it reads any authority. The procedure adds two checks of its own but does not count them as proof. It reads the root again after the backup is verified and refuses if the root has moved or a new lock file has appeared. It also publishes with the root it first read as the expected old value, so a writer that moved the root makes the repair fail as a refusal ([transition plan](../../lib/060-the-transition-plan.sh)). It never inspects process tables or PID files, because they do not cover other hosts.

**Backup.** Before its first write, the procedure copies the store's entire Git directory: the dedicated store directory, or in `self` mode the project's Git directory, because that is the store. The copy goes to a backup directory the operator names. The path must not exist yet and must not be inside the store, and the procedure never picks one on its own. The copy keeps every relative path, every file's bytes and permission bits, and symbolic links as links without following them. Any other special file makes the procedure refuse before copying. If the filesystem lacks room for the copy, the procedure refuses before copying. After copying, it compares the two trees (the set of paths, their types, modes and bytes), and any difference makes it refuse with the store untouched and the partial backup left for inspection.

**Receipt.** Once the backup is verified, the procedure writes a receipt to `<backup>.receipt.json`, beside the backup and outside both trees. It writes the receipt to a temporary file and renames it into place, and it prints the same content as a JSON line. The receipt names the store, the backup path, the root it read, the file count, byte count and a digest of the backup's manifest, the classes found, and a `status`. The status starts as `pending` and is replaced by `repaired` (with the new root), `refused` or `failed`. A receipt still at `pending` marks an interrupted repair and counts as failed. Because publication is one compare-and-swap, the store then holds either the receipt's root, so nothing was published, or the repaired root.

**Order.** Assertion, then read and classify, then refuse or report "nothing to repair" if either applies. Otherwise: backup, verify, receipt, root check, build the replacement tree, publish once against the expected old root, run the `doctor` checks, and write the final receipt. Lock files are removed after the receipt is written and before publication, and only those the class table allows.

## Ambiguous ownership

The procedure refuses and names the class whenever:

- two distinct records, each still live, could own the same path, an overlapping prefix, or the same semaphore slot (this includes `path-overlap`, two job records that list one path, and `sem-capacity` over capacity, where nothing says which slot to drop);
- a record that may be live has a holder or job that cannot be determined: it is malformed and not provably expired, it is an orphan with no job entry, its job entry names another job (`job-ref-name`), or its family cannot be resolved (`parent-missing`, `parent-holder`, `family-cycle`).

No winner is inferred: not by the newest `claimed` time, the lower object ID, the index entry that happens to be present, or which record decodes. The refusal is a structured event that names the class and the subjects, it exits non-zero, and the root, objects and refs stay unchanged.

## When the procedure refuses

A refused store stays refused by every ordinary command. The operator has three ways out. Each one runs with every client stopped and after a backup.

1. **Reconcile by hand.** The operator decides who owns what, for example by confirming with each holder that a job has finished, builds a consistent tree, and publishes it with an expected-old-root `update-ref`. Then `git locks doctor` must report healthy before clients resume ([state integrity](../state-integrity.md#diagnosis-and-recovery)). This is the operator's decision, not the tool's.
2. **Restore a backup** under the rules below.
3. **Retire the store.** Move it aside, keep it, and let the next command create an empty one. Every reservation is gone, so every holder must stop and claim again. This is a deliberate loss of all authority, not a repair.

## Restore and rollback

**Restore** means replacing the store's Git directory with a backup copy:

1. Stop every client, as defined above.
2. Move the current store aside and keep it. Never delete it as part of the restore.
3. Copy the backup into place byte for byte.
4. Check version compatibility. The client used to verify and the clients that resume must read the backup's format. A backup with a legacy per-ref layout needs the [upgrade](../state-protocol.md#upgrade) before current clients can use it. A backup holding `git-locks-slot/2` needs 0.9.0 or later. A backup holding legacy records without `acquisition` needs the repair above. The [storage lifecycle rollback rules](storage-lifecycle.md#format-version) apply. A restore never downgrades the client in the same step.
5. Verify: `git locks doctor` exits 0 with `"healthy":true`, or exits 1 reporting only `parent-expired` findings (see [expired families](#expired-families)). Then, with a fresh job name `<job>` and a path `<path>` no one holds, run `git locks claim --job <job> --holder <holder> <path>` and note the `acquisition` it reports, then `git locks extend --job <job> --ttl <seconds> --acquisition <id>`, then `git locks release --job <job> --acquisition <id>`. Each must exit 0, and the release must report `released`. If any step fails, the restore has failed. Do not resume clients.
6. Assess the authority loss below, then resume clients.

**What rollback cannot promise.** A backup is the state at one moment, and restoring it rewinds everything after that moment:

- Reservations granted after the backup disappear. Their holders still believe they hold them, and another job can now claim the same paths. Every job that acquired after the backup must stop and claim again before clients resume.
- Reservations released or swept after the backup come back as held until they expire or are released. Their acquisition IDs still work for a guarded release.
- Extensions made after the backup are lost, so leases end earlier than their holders expect. Expiry times are absolute, so a restore never lengthens a lease.
- Semaphore creations, deletions and slot changes made after the backup are undone.
- The backup the procedure takes is a copy of the damaged store. Restoring it undoes the repair and brings the damage back. It cannot recover a healthy state that no backup ever captured, or an object that was already missing when the backup was taken.
- In `self` mode the store is the project's own Git directory, so the backup is too, and restoring it also rewinds the project: branches, tags, commits, the index, configuration and anything else written there after the backup. The moved-aside directory from step 2 still holds that work, and the operator must carry it back (for example by fetching the project's refs from it) before the project is used again. This is one more reason to use a dedicated store ([storage lifecycle](storage-lifecycle.md#retention)).
- The tool cannot see what happened between the backup and the restore. The assessment comes from the operator's own job logs and receipts: the jobs that acquired, extended or released in that interval.

The procedure never restores by itself, and it never rewinds the root to an older value as a repair. That is the blind ref rewind the issue rules out.

## Fixtures

Each fixture starts from the healthy store that `setup()` in [`test/store-integrity.py`](../../test/store-integrity.py) builds at `GIT_LOCKS_NOW=100`: jobs `a` (`src/a.md`) and `b` (child of `a`, `src/b.md`) held by `alice` with a TTL of 60, semaphore `gpu` with capacity 2, and slots `s1` (`alice`) and `s2` (`bob`). The production binary builds only that healthy baseline. The damage is built independently: record bytes with `git hash-object -w --stdin`, trees with `git mktree` through that file's `publish()`, the root with `git update-ref`, and lock files written directly to the filesystem. "Path hash" means `git hash-object --stdin` of the path with no trailing newline, which is what both 0.3.0 and the current client write ([path hashes](../../lib/035-path-hashes.sh)). Each repair fixture must end with these results: the backup is byte-identical to the input store, `doctor` reports healthy, `list` shows exactly the jobs listed, and a guarded claim, extend and release succeed. A row in either table that lists several modes is one fixture per mode, each with the same expected outcome.

| Fixture | Class | Damage, built independently | Clock | Expected state after recovery |
| --- | --- | --- | --- | --- |
| `legacy-030-expired` | Malformed record | Add the 0.3.0 record `schema: git-locks/1`, `job: old`, `holder: carol`, `claimed: 10`, `expires: 70`, `family: 0`, `paths:`, `legacy/a.md` (each line ending in a newline, as 0.3.0 writes it) at `jobs/old` and at `paths/<hash of legacy/a.md>` | 100 | Both entries removed; every other entry identical; `list` shows `a` and `b`; `check legacy/a.md` reports free |
| `legacy-022-expired` | Malformed record | As above without the `family:` line (the 0.2.x shape) | 100 | As above |
| `legacy-slot-expired` | Malformed record | Add `schema: git-locks-slot/1`, `semaphore: gpu`, `job: s0`, `holder: carol`, `claimed: 10`, `expires: 70` at `sem/gpu/slots/s0` | 100 | `sem/gpu/slots/s0` removed; `sem/gpu/gen` replaced; `sem/gpu/meta`, `s1` and `s2` identical; `sem show gpu` reports 2 live |
| `missing-path` | Index | `store-integrity.py` mode `missing-path` | 100 | `paths/<hash of src/a.md>` names `jobs/a`'s record again; `list` shows `a` and `b` |
| `wrong-path` | Index | Mode `wrong-path` (the entry for `src/a.md` names `b`'s record, which does not list it) | 100 | The entry names `a`'s record; `list` shows `a` and `b` |
| `stray-path` | Index | Mode `stray-path` | 100 | `paths/fff…` removed; `list` shows `a` and `b` |
| `orphan-expired` | Index | Mode `orphan-path` (removes `jobs/b`) | 200 | `paths/<hash of src/b.md>` removed; `list` shows `a` as expired |
| `state-lock` | Lock residue | Write any bytes to `refs/locks/state.lock` in the dedicated store | 100 | The file is gone; the root object ID is unchanged; `list` shows `a` and `b` |
| `packed-refs-lock` | Lock residue | Write any bytes to `packed-refs.lock` in the dedicated store | 100 | As `state-lock` |
| `combined` | Malformed record and lock residue | `legacy-030-expired` plus `state-lock` | 100 | Both repairs in one publication, as in each fixture |

These inputs must be refused with the class named and the root, objects and refs unchanged:

| Fixture | Class | Damage | Clock |
| --- | --- | --- | --- |
| `legacy-030-live` | Malformed record, live | `legacy-030-expired`'s damage | 50 |
| `legacy-parent` | Malformed record with a child | The 0.3.0 record at `jobs/a` and `a`'s path entry, `expires: 70`, with `b` still naming `a` as parent | 100 |
| `bad-meta` | Everything else | `sem/gpu/meta` rewritten with `capacity: x` | 100 |
| `missing-object` | Missing object | Delete the loose object file of `b`'s record | 100 |
| `legacy-beside-root` | Incomplete migration | `git update-ref refs/locks/jobs/legacy <b's record>` beside the root | 100 |
| `orphan-live` | Index, ambiguous | Mode `orphan-path` | 100 |
| `two-owners` | Ambiguous ownership | Two fixtures: mode `prefix-overlap`; and `a`'s record copied with `job: c` to `jobs/c`, so two live jobs list `src/a.md` | 100 |
| `families` | Everything else | Modes `missing-parent`, `parent-holder`, `family-cycle` | 100 |
| `semaphores` | Everything else | Modes `missing-meta`, `missing-gen`, `over-capacity` | 100 |
| `unknown-entry` | Everything else | Mode `unknown-entry` | 100 |
| `self-packed-lock` | Lock residue outside `refs/locks/` | `packed-refs.lock` in a `self`-mode store | 100 |

## Evidence and limits

The baseline is the commit in the front matter, `60f7324` on `main`. Source citations describe static inspection at that commit.

- [`snapshot`](../../lib/050-the-snapshot.sh) refuses legacy refs unless migration is running, and refuses a root alongside legacy refs even then. [`validate_snapshot`](../../lib/055-record-validation.sh) refuses an empty or absent `acquisition`. `doctor` sets `DIAGNOSTIC_READ` and reports findings instead ([main](../../lib/990-main.sh)).
- [`cmd_migrate`](../../lib/185-migrate.sh) runs `snapshot` with legacy refs allowed, then `doctor`, and publishes the root and the deletions in one `update-ref --stdin` transaction.
- [`test/acquisition-identity.py`](../../test/acquisition-identity.py) (`stored_acquisition`) shows an invalid stored acquisition making every listed path and semaphore command exit 2 with `store-read`, the root unchanged, and `doctor` reporting `record-decodes` or `sem-record`. [`test/store-integrity.py`](../../test/store-integrity.py) builds twelve damage modes with `mktree` and checks sixteen entry points against them.
- Tags `v0.2.2`, `v0.3.0` and `v0.3.1` show the record formats. 0.2.2 writes lock records without `family` or `acquisition`, 0.3.0 adds `family`, and 0.3.1 adds `acquisition` to lock and slot records. `v0.7.0` has no `invalid acquisition` check; its `doctor` reports a missing acquisition as a `record-decodes` finding.

**Probe.** A one-off probe ran in the guarded Docker worker against the baseline. It used the `v0.3.0` and `v0.7.0` builds of `bin/git-locks`, saved in the checkout as untracked files `probe-030` and `probe-070` (for example `git cat-file -p` of each tag's `bin/git-locks` blob). To rerun it, save this script as an untracked `probe61.sh` and run `python3 scripts/docker-run.py bash probe61.sh`.

```bash
#!/usr/bin/env bash
set -uo pipefail
V030=/work/source/probe-030
OLD=/work/source/probe-070
NEW=/work/source/bin/git-locks
export GIT_LOCKS_STORE=/tmp/p61.git GIT_LOCKS_NOW=100 GIT_LOCKS_TEST_HOOKS=1
"${V030}" claim --job a --holder alice --ttl 60 src/a.md
"${V030}" claim --job b --holder bob --ttl 60 src/b.md
"${NEW}" list; echo "rc=$?"
"${NEW}" migrate --offline; echo "rc=$?"
"${OLD}" doctor; echo "rc=$?"
"${OLD}" release --job a; echo "rc=$?"
GIT_LOCKS_NOW=200 "${OLD}" sweep; echo "rc=$?"
"${OLD}" doctor; echo "rc=$?"
"${NEW}" migrate --offline; echo "rc=$?"
"${NEW}" doctor; echo "rc=$?"
"${NEW}" claim --job c --holder carol src/a.md; echo "rc=$?"
```

| Step | Result |
| --- | --- |
| Current `list` on the 0.3.0 per-ref store | exit 2, `legacy per-ref state: stop all writers, then run git locks migrate --offline` |
| Current `migrate --offline` | exit 2, `... record 87a1c82…: invalid acquisition` |
| 0.7.0 `doctor` | exit 1, `record-decodes` "has no acquisition id" for both records, plus `path-ref-stray` for both index refs |
| 0.7.0 `release --job a` | exit 0, `released` |
| 0.7.0 `sweep` at clock 200 | exit 0, `swept` job `b` |
| 0.7.0 `doctor` | exit 0, healthy |
| Current `migrate --offline`, `doctor`, `claim` | each exit 0; doctor healthy |

The 0.7.0 `path-ref-stray` findings name index refs whose hash matches the stored path under both clients' hashing. They appear to be a false positive of the 0.7.0 doctor on 0.3.0 records; they disappear once the records are removed. This record does not depend on them, and no current behavior is involved.

**Limits.** The baseline probe predates the implementation. The guarded recovery suite now exercises the fixture table in both object formats. The probe covered one old-client version (0.7.0) for the per-ref route and a sequential store with no semaphores. It did not exercise 0.3.1 through 0.6.x, legacy slot records, or a `self`-mode store. No test here exercises power loss or a backup on a full disk. Statements about lock files assume Git's files ref backend, as the [storage lifecycle](storage-lifecycle.md#evidence-and-limits) does.

## Implementation boundary

git-stunts/locks#142 implements this record. The procedure must:

- refuse without the offline assertion, before reading authority;
- refuse a legacy per-ref store with the existing message, and refuse every `refuse` class and every ambiguous case with a structured event that names the class;
- report "nothing to repair" with exit 0 and no writes on a store with no lock residue whose `doctor` result is healthy or has only `parent-expired` findings;
- follow the order, backup and receipt rules above;
- in `self` mode, leave every ref outside `refs/locks/` and every file it does not repair byte-identical;
- pass every fixture in both tables, on SHA-1 and SHA-256 stores.

git-stunts/locks#148 ports the same contract to the Rust preview. After git-stunts/locks#142 ships, changing a class from `repair` to `refuse`, or the reverse, changes operator-facing behavior and needs a CHANGELOG entry. Data that a repair under this contract removes can be recovered only from the backup the contract requires.
