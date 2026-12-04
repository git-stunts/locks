---
schema: "git-locks-decision/1"
id: "storage-lifecycle"
status: "proposed"
decider: "James Ross"
decided: null
task: "GL-011"
issue: "https://github.com/git-stunts/locks/issues/69"
created: "2026-12-03"
baseline_commit: "15d5aa9ef072fc8986902d9f9931fc8fd3e6da53"
---

# Storage lifecycle

## Proposed decision

The store promises a finite lifecycle with five parts. Each is a recommendation that awaits James Ross's decision. Accepting this record sets `status` to `accepted` and records the date in `decided`.

1. **Retention.** The store retains the current root and everything reachable from it. It retains nothing else by reference. Unpublished candidates, superseded roots, and the objects that only an old snapshot reaches are protected only by Git's default object grace, `gc.pruneExpire` of two weeks.
2. **Quiescence.** Destructive reclamation, meaning any prune horizon shorter than the two-week default, requires that every client is stopped. This record specifies no online pin protocol.
3. **Durability.** Publication is atomic against process crashes. It is not durable against power loss or an operating-system crash. The store sets no fsync configuration. An operator who needs power-loss hardening sets it in the store's own configuration.
4. **Format.** Each record names its schema, and the root accepts a closed set of entries. A client refuses any schema or entry it does not know. There is no store-level format marker yet. New stores stay SHA-1.
5. **Growth.** After quiescent maintenance, the store holds exactly the objects reachable from `refs/locks/state`. For a fixed set of paths and semaphores, that count does not depend on the number of claim and release cycles.

The store does not enable the reflog.

## Why

The authority is one direct ref, `refs/locks/state`, that names a tree ([state protocol](../state-protocol.md)). A tree has no parent, so the store keeps no chain of earlier roots. Every publication writes a new root tree and new subtrees for the entries it changes. The previous root and any failed compare-and-swap candidate become unreachable at once ([design options](../design-options.md#object-retention-and-maintenance)).

Git removes unreachable objects only through `gc` or `prune`. The tool never runs either; `lib/` contains no `gc`, `prune`, or reflog configuration at the baseline. Store operations use plumbing (`hash-object -w`, `read-tree`, `update-index`, `write-tree`, `update-ref --stdin`), and none of these commands runs `git gc --auto`. A dedicated store therefore grows until someone maintains it. In `self` mode, the project's own commands can run `git gc --auto`, with Git's default grace.

The three options in the issue lead to different promises:

| Option | Consequence |
| --- | --- |
| Offline destructive maintenance with finite retained evidence | Simple, and every rule can be tested. Operators must stop clients to reclaim space beyond the two-week grace. **Recommended.** |
| A separately designed online snapshot-retention protocol | No downtime. It needs pins that Git can follow (object edges or refs) and a proof that no object can be pruned between selection and pinning. A pin ref under `refs/locks/` is a format change, because current clients refuse every ref there except the root. Defer this to its own issue, blocked by this decision. |
| Unbounded retention of successful history | Rejected. Growth has no bound, and history does not protect unpublished candidates. |

## Retention

| Object class | Must survive | How it survives |
| --- | --- | --- |
| The current root and every object reachable from it | While the root names it | Git reachability from `refs/locks/state`. The [state-coherence test](../../test/state-coherence.py) runs `git gc --prune=now` and checks that the root and its entries are unchanged and that `doctor` passes. |
| Candidate objects of an in-flight publication | From write until publication or abandonment | Only by modification time: Git keeps loose objects newer than the prune horizon, and refreshes the time of an object that is written again ([git-gc notes](https://git-scm.com/docs/git-gc#_notes)). |
| Objects reachable only from a superseded root | Not retained by contract | A paused reader that still needs them is protected only by the grace period. See the paused-reader scenario. |
| Successful history | Not retained | No product feature reads history. Queryable history is git-stunts/locks#9 and git-stunts/locks#79. |
| Retained evidence: the record a `dirs/` entry names, and each semaphore's `meta` and `gen` blobs | While the entry stays in the current root | Reachability. A `dirs/` entry is never removed when its record is released ([claim planning](../../lib/090-claim-planning.sh), [release](../../lib/110-release.sh)), so the last record to touch each directory prefix stays reachable. Whether those entries stay is git-stunts/locks#62's decision. |

The grace period for unreachable objects is Git's `gc.pruneExpire` default, `2.weeks.ago`. The store does not override it. Two weeks is far longer than any bounded operation: one publication attempt writes its candidate and publishes it within one process, and replanning is bounded by `RETRIES=200` ([prelude](../../lib/000-prelude.sh)). Only a stopped or suspended process can exceed it.

## Quiescence

Destructive reclamation requires stopped clients. "Stopped" has the meaning that offline migration already uses: no client that could read or write the store is running, including readers, `with` wrappers and their cleanup, and workers that could retry later ([upgrade](../state-protocol.md#upgrade)). The tool cannot prove this. Maintenance therefore needs an explicit operator assertion, as `git locks migrate --offline` does ([migration](../../lib/185-migrate.sh)).

Non-destructive maintenance may run beside active clients. Repacking, and pruning with the default two-week horizon, keep every object a live operation can still need, within the limits of Git's documented mitigations. Git states that these mitigations reduce the risk but are not a complete solution ([git-gc notes](https://git-scm.com/docs/git-gc#_notes)).

An online protocol must close the race between selecting a snapshot and publishing its pin, and must retire pins of crashed or paused readers. This record does not specify one. If James chooses one, its design needs its own issue, and git-stunts/locks#80 gains an edge to it.

## Durability

Two properties are separate:

- **Atomic publication.** A publication is one `update-ref --no-deref --stdin` transaction that updates or creates the root against its expected value ([transition plan](../../lib/060-the-transition-plan.sh)). Other processes see the old root or the new root, never a mixture. A process killed at any point leaves either the old root or the new one. Its candidate objects, if any, are garbage that grants nothing ([state protocol](../state-protocol.md#read-plan-publish)).
- **Power-loss durability.** Git writes the data, but only fsync makes it survive an unclean system shutdown. Store Git ignores system and global configuration and reads only the store's own configuration ([store trust](../store-trust.md)). New stores are created with no configuration beyond Git's defaults ([store initialization](../../lib/040-the-store.sh)). Git's platform default is equivalent to `core.fsync=committed,-loose-object`: loose objects and references are not hardened, and the store writes both on every publication. On macOS the default `core.fsyncMethod` is `writeout-only`, which Git says may not be durable after a system crash ([git-config](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corefsync)).

The supported crash model is a **process crash**: kill, out-of-memory termination, or an interrupted shell. An operating-system crash or a power loss is outside the model. After one, the root can roll back to an earlier state, or it can name objects that never reached the disk. A rollback loses recent reservations; on one machine, their holders lost their processes in the same event. A root that names a missing or damaged object makes every ordinary command fail closed with `store-read`, because no client reports an unreadable root as free ([state protocol](../state-protocol.md#bounds-and-evidence)). Offline repair of such a store is git-stunts/locks#61. Process-level tests cannot show physical power-loss behavior, and this record claims none.

The store sets neither `core.fsync` nor `core.fsyncMethod`. Setting them per invocation would cost an fsync on every publication, and git-stunts/locks#91 has not measured that cost. An operator who needs hardening can set both in the store's own configuration, for example `core.fsync=objects,reference` and `core.fsyncMethod=fsync`; store Git honors store-local configuration. Turning hardening on by default is reversible and can follow the measurement.

## Format version

A client identifies the store format from three checks, all made on every ordinary snapshot ([snapshot](../../lib/050-the-snapshot.sh), [record validation](../../lib/055-record-validation.sh)):

1. **Layout.** `refs/locks/state` is the only ref under `refs/locks/`, and it is a direct ref to a tree. Any other ref there is legacy per-ref state, which ordinary commands refuse.
2. **Entries.** Every tree entry is an ordinary blob under `jobs/`, `paths/`, `dirs/`, or `sem/<name>/{meta,gen,slots/}`. Any other entry is refused as `unknown state entry`.
3. **Records.** Each authoritative record names its schema: `git-locks/1` for locks, `git-locks-sem/1` for semaphore capacity, and `git-locks-slot/1` or `git-locks-slot/2` for slots. A record whose schema does not match its role is refused.

The layout has no stored version label. `git-locks-state/1` appears only in the `migrated` event that offline migration prints ([migration](../../lib/185-migrate.sh)); it is not written to the store.

**Refusal.** An unsupported client refuses the whole store, not one record. Every ordinary snapshot validates every entry, and any failure is a `store-read` error with exit 2. A pre-0.8.0 client expects blobs at per-record refs and rejects the tree root. A 0.8.0 client rejects a `git-locks-slot/2` record with `expected schema git-locks-slot/1` ([README](../../README.md), [CHANGELOG 0.9.0](../../CHANGELOG.md)).

**Offline migration.** A layout change follows the 0.8.0 procedure: stop all clients, back up, repair with the old client, run `git locks migrate --offline`, then run `git locks doctor`. Migration validates the old state with doctor, preserves record object IDs, and creates the root while deleting the legacy refs in one transaction. Re-running it on a migrated store returns the same root ([upgrade](../state-protocol.md#upgrade)). A record schema change needs no migration when, as in 0.9.0, the new schema is written only when a caller uses the new feature.

**Rollback.** A rolled-back client reads the store only while the store contains nothing it rejects:

- 0.9.0 to 0.8.0: readable while the root holds no `git-locks-slot/2` record. Weighted slots appear only for counts above one ([semaphores](../../lib/170-semaphores.sh)). A released weighted slot leaves the root. An expired one stays until the next acquisition on its semaphore evicts it, or until `sem delete`.
- 0.8.0 to an earlier client: not readable. There is no reverse migration; restore the backup taken before migration.

**Recommendation.** Keep the per-record schemas and the closed entry set as the format identification for now. Require the next layout change, whether git-stunts/locks#62's prefix layout, a history ref from git-stunts/locks#79, or the Rust core's format in git-stunts/locks#73, to introduce an explicit store-format marker as part of its offline migration. Adding a marker now would be a breaking change in its own right, because current clients refuse an unknown entry, and nothing needs it yet.

**Object format.** New stores stay SHA-1 (`init -q --bare --object-format=sha1 --template=` in [store initialization](../../lib/040-the-store.sh)). Existing SHA-256 stores keep their format, and the state-coherence test exercises one. The reason to keep SHA-1 is the Rust core: the [native-library audit](../native-library-audit.md) found experimental SHA-256 gates in libgit2 and its Rust binding. Changing the default cannot be undone for stores already created, so it waits for a library with demonstrated SHA-256 parity.

## Growth bound

The bound is stated so that git-stunts/locks#80 can assert it directly.

After maintenance on a dedicated store with all clients stopped and a prune horizon of `now`:

1. `git count-objects -v` reports `count: 0` (no loose objects) and `garbage: 0`.
2. The object count, `in-pack`, equals `git rev-list --objects refs/locks/state | wc -l`, the objects reachable from the root.
3. For a fixed workload shape (a fixed set of job names, paths, directory prefixes, and semaphores), the count after maintenance is the same for every cycle count N ≥ 1.

The reachable set is bounded by the root's contents, not by its history. Entries under `jobs/`, `paths/` and `dirs/` are flat (`paths/<hash>`, `dirs/<hash>`), so the reachable count is at most `5 + 4S + L + D`:

- 5: the root tree and at most four top-level subtrees (`jobs`, `paths`, `dirs`, `sem`).
- 4S: for each of S semaphores, its tree, its `slots` tree, and its `meta` and `gen` blobs.
- L: the distinct live and not-yet-removed records (lock records and slot records).
- D: one record per `dirs/` entry, fewer when entries share a record.

A `dirs/` entry exists for every directory prefix that any claim ever reserved or passed through, and release never removes it. D therefore grows with the number of distinct directories, never with the number of cycles. Removing those entries is git-stunts/locks#62's decision.

In `self` mode the store shares the project's object database. The bound then applies to the objects reachable from `refs/locks/state` alone, and maintenance must not remove the project's own objects.

**Probe.** A one-off probe ran in the guarded Docker worker (Git 2.39.5) against a fresh dedicated store built by `bin/git-locks` at the baseline. It created semaphore `gpu` with capacity 3, then ran N cycles of: `claim --job j --holder h src/a/x.md docs/`, `extend --job j --ttl 600`, `release --job j`, `sem acquire gpu --job w --holder h`, and `sem release gpu --job w`. It then ran `git gc -q --prune=now` with no client running.

| Cycles N | Loose objects before maintenance | Objects after maintenance (`in-pack`) | Reachable from the root | Loose after |
| --- | --- | --- | --- | --- |
| 1 | 25 | 7 | 7 | 0 |
| 10 | 205 | 7 | 7 | 0 |
| 40 | 805 | 7 | 7 | 0 |

Each cycle of five publications left 20 unreachable loose objects, which is the unbounded growth without maintenance. After maintenance the count was 7 at every N: the root, `dirs`, `sem` and `sem/gpu` trees, the `meta` and `gen` blobs, and one released record that all three `dirs/` entries (`src/`, `src/a/`, `docs/`) still name. The bound gives `5 + 4·1 + 0 + 3 = 12`. The store had no `logs/` directory and no configuration beyond `core.repositoryformatversion`, `core.filemode` and `core.bare`.

## JSON OIDs and empty parents are not reachability

Git follows only object edges and refs. An object ID written as text, whether in a JSON field, a record blob, or a process's memory, does not keep that object alive. An empty commit used as a common parent does not keep its children alive either, because a parent has no edge to its children.

The committed [SHA-1/SHA-256 GC experiment](../studies/hierarchical-intentions/README.md#gc-experiment-an-empty-parent-is-not-a-retention-root) shows both. In each hash format, with a ref on the newer of two sibling commits that share an empty parent, `git gc --prune=now` removed the older sibling and its unique tree. It also removed a commit whose ID the harness held only as a string. Only a parent edge from the referenced commit retained the older state ([result](../studies/hierarchical-intentions/evidence/result.json): `empty_parent_does_not_retain_sibling`, `unpublished_candidate_pruned`, and `reachable_parent_chain_retains_old` are true for `sha1` and `sha256`). The production root is a tree and cannot have a parent at all.

## Reflog

The store does not enable `core.logAllRefUpdates`. Store Git ignores global configuration, and a bare repository defaults to no reflog. Even `true` would not log the root, because Git creates logs automatically only for `refs/heads/`, `refs/remotes/`, `refs/notes/`, and `HEAD`; it would take `always`.

A reflog would not deliver history (git-stunts/locks#9). `transact` passes no `-m` message, so entries carry only the operating-system identity and time. Deleting a ref deletes its log. Logs expire after `gc.reflogExpire`. It would also defeat the growth bound: `git gc` keeps every object a reflog entry reaches, so each superseded root would survive until its entry expires, which Git's defaults (`gc.reflogExpireUnreachable` and `gc.reflogExpire`) set at 30 to 90 days. A project in `self` mode that sets `core.logAllRefUpdates=always` gets this retention for its store root as well.

## Scenarios

| Scenario | What happens under this contract |
| --- | --- |
| Paused reader | A reader stops after reading root R1, and later writers publish R2. R1's unique objects are unreachable. Default-grace maintenance keeps them for two weeks. Destructive maintenance requires the reader to be stopped first. If a reader resumes after its objects are gone, its next read fails closed with `store-read`. A writer in the same position cannot publish: either it cannot read R1 to build its candidate, or its root comparison against R1 fails and it replans from the current root. |
| Failed candidate | The losing writer's candidate tree and record blobs are never referenced. They stay loose until maintenance removes them after the grace period, or at once under quiescence. They never grant a reservation. |
| Rollback | A downgraded client refuses the whole store while it holds a record or layout the client does not know, and reads it otherwise. See the rollback rules under Format version. |
| Crash | A killed process leaves the old root or the new one, plus garbage. A power loss can roll the root back or leave it naming missing objects; the store then fails closed until offline repair (git-stunts/locks#61). |

## Evidence and limits

The baseline is the commit in frontmatter, `15d5aa9` on `main` after release 0.9.0. Line references describe static inspection at that commit.

- [`create_store`](../../lib/040-the-store.sh) initializes with `--object-format=sha1 --template=` and per-invocation `-c core.hooksPath=/dev/null -c core.fsmonitor=false`; `store_git` sets `GIT_CONFIG_NOSYSTEM=1` and `GIT_CONFIG_GLOBAL=/dev/null`.
- [`transact`](../../lib/060-the-transition-plan.sh) publishes with `update-ref --no-deref --stdin` and adds only `core.filesRefLockTimeout=0` and `core.packedRefsTimeout=0`.
- [`snapshot`](../../lib/050-the-snapshot.sh) refuses every ref under `refs/locks/` other than the root, and [`validate_snapshot`](../../lib/055-record-validation.sh) refuses unknown entries and schemas.
- [`plan_sem_acquire`](../../lib/170-semaphores.sh) writes `git-locks-slot/2` only for counts above one.
- [Offline migration](../../lib/185-migrate.sh) prints `git-locks-state/1` and writes no marker.
- [`test/state-coherence.py`](../../test/state-coherence.py) checks current-state retention through `git gc --prune=now` and a SHA-256 store.
- Git's [`gc.pruneExpire`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-gcpruneExpire), [`core.fsync`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corefsync), and [`core.logAllRefUpdates`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corelogAllRefUpdates) documentation, read for Git 2.56. The probe's Git was 2.39.5; the defaults cited here are the same in both.

The growth probe ran sequential CLI cycles. It did not inject failed candidates, interleave writers, or measure bytes. git-stunts/locks#80 owns the churn fixture with failed candidates, and git-stunts/locks#91 owns load measurement. No test here exercises power loss.

## Implementation boundary

git-stunts/locks#80 implements maintenance against this record after acceptance. It must refuse without an explicit quiescence assertion, use the `now` horizon only under that assertion, and assert the three growth conditions above for SHA-1 and SHA-256 stores. In `self` mode it must either preserve every object and ref outside `refs/locks/` or refuse.

git-stunts/locks#73 must keep the three format checks, refuse unknown schemas and entries, and keep SHA-1 as the default for new stores. The first layout change it makes introduces the store-format marker through offline migration.

Changing the grace period, the quiescence rule, or the format rules after git-stunts/locks#80 or git-stunts/locks#73 implements them needs a versioned CHANGELOG entry.
