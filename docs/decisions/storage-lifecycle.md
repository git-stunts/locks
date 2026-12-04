---
schema: "git-locks-decision/1"
id: "storage-lifecycle"
status: "accepted"
decider: "James Ross"
decided: "on merge"
task: "GL-011"
issue: "https://github.com/git-stunts/locks/issues/69"
created: "2026-12-03"
baseline_commit: "15d5aa9ef072fc8986902d9f9931fc8fd3e6da53"
---

# Storage lifecycle

## Decision

James Ross decides this record. Decision records are merged only by him, so the merge that adds this file is the acceptance, and its date is the decision date. The store promises a finite lifecycle with five parts:

1. **Retention.** The store retains the current root and everything reachable from it. It retains nothing else by reference. Unpublished candidates, superseded roots, and the objects that only an old snapshot reaches are protected only by Git's default object grace, `gc.pruneExpire` of two weeks.
2. **Quiescence.** Destructive reclamation requires that every client is stopped. Destructive means any operation that can delete an unreachable object younger than two weeks: a prune horizon shorter than the default (`git gc --prune=<date>`), plain `git prune` without `--expire` of at least two weeks, or `git repack -a -d` (`-ad`). This record specifies no online pin protocol.
3. **Durability.** Publication is atomic against process crashes. It is not durable against power loss or an operating-system crash. The store sets no fsync configuration. An operator who needs power-loss hardening sets it in the store's own configuration.
4. **Format.** Each record names its schema, and the root accepts a closed set of entries. A client refuses any schema or entry it does not know. There is no store-level format marker yet. New stores stay SHA-1.
5. **Growth.** After quiescent maintenance, a dedicated store holds exactly the objects reachable from `refs/locks/state`. That count never exceeds `5 + 4S + L + D`, and for a fixed workload run in a fixed sequential order it does not depend on the number of claim and release cycles.

The store does not enable the reflog.

## Why

The authority is one direct ref, `refs/locks/state`, that names a tree ([state protocol](../state-protocol.md)). A tree has no parent, so the store keeps no chain of earlier roots. Every publication writes a new root tree and new subtrees for the entries it changes. The previous root and any failed compare-and-swap candidate become unreachable at once ([design options](../design-options.md#object-retention-and-maintenance)).

Git removes unreachable objects through `gc`, `prune`, and `repack`. `git gc` keeps unreachable objects younger than its prune horizon, `gc.pruneExpire`, which defaults to two weeks. Plain `git prune` has no such default: without `--expire` it removes every unreachable loose object at once, whatever its age ([git-prune](https://git-scm.com/docs/git-prune)); the two-week grace exists only because `gc` passes its horizon to `prune`. `git repack -a -d` does not keep them either: unreachable objects left in an old pack are deleted with that pack immediately, whatever their age; `-A` exists to turn them loose instead ([git-repack](https://git-scm.com/docs/git-repack#Documentation/git-repack.txt--A)). The tool runs none of these; `lib/` contains no `gc`, `prune`, `repack`, or reflog configuration at the baseline. Store operations use plumbing (`hash-object -w`, `read-tree`, `update-index`, `write-tree`, `update-ref --stdin`), and none of these commands runs `git gc --auto`. A dedicated store therefore grows until someone maintains it.

In `self` mode the store is the project's own Git directory, and the project's ordinary commands can run `git gc --auto`, or on current Git `git maintenance run --auto`, whose default tasks include `gc`. Those commands read the user's system, global, and local configuration, unlike store Git ([store trust](../store-trust.md)). The project's effective `gc.auto` decides when that automatic `gc` runs, and its effective `gc.pruneExpire` decides what it removes. If `gc.pruneExpire` is shorter than two weeks, for example `now`, the project's own commands break the quiescence rule while clients run. The contract holds in `self` mode only when `gc.pruneExpire` keeps the two-week default and nobody runs a destructive command in the project; otherwise use a dedicated store.

The three options in the issue lead to different promises:

| Option | Consequence |
| --- | --- |
| Offline destructive maintenance with finite retained evidence | Simple, and every rule can be tested. Operators must stop clients to reclaim space beyond the two-week grace. **Chosen.** |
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

The grace period for unreachable objects is Git's `gc.pruneExpire` default, `2.weeks.ago`. The store does not override it. Two weeks is far longer than any bounded operation: one publication attempt writes its candidate and publishes it within one process, and replanning is bounded by `RETRIES=200` ([prelude](../../lib/000-prelude.sh)). The grace counts from each object's last write, though, not from when its root was replaced. It therefore protects a running operation's new objects, but not the old objects of a root that was written more than two weeks ago and is replaced while the operation runs. See Quiescence for what that costs.

## Quiescence

Destructive reclamation requires stopped clients. "Stopped" has the meaning that offline migration already uses: no client that could read or write the store is running, including readers, `with` wrappers and their cleanup, and workers that could retry later ([upgrade](../state-protocol.md#upgrade)). The tool cannot prove this. Maintenance therefore needs an explicit operator assertion, as `git locks migrate --offline` does ([migration](../../lib/185-migrate.sh)).

Non-destructive maintenance may run beside active clients. Only these commands qualify: `git gc` with a two-week prune horizon, written explicitly as `git -c gc.pruneExpire=2.weeks.ago --git-dir=<store> gc`; `git prune --expire=2.weeks.ago` or a longer expiry; and `git repack -A -d` or `git repack -a -k`, which turn unreachable packed objects loose or keep them. The repack forms reclaim almost nothing: they keep every unreachable object, whether loose or, after a `gc` on Git 2.41 or later, in a cruft pack, which is the default there ([gc.cruftPacks](https://git-scm.com/docs/git-config#Documentation/git-config.txt-gccruftPacks)); `-A -d` keeps cruft-packed objects and `-a -d` deletes them. Plain `git prune` and `git repack -a -d` are destructive and require stopped clients: the first can delete a writer's candidate objects just before it publishes, and the second can delete the packed objects of a superseded root that a paused reader still needs. The horizon must be explicit for dedicated stores too. Only the tool's own Git calls ignore system and global configuration; an operator's `git --git-dir=<store> gc` reads them, so an effective `gc.pruneExpire` shorter than two weeks, for example `now` in the operator's global configuration, turns a plain `git gc` destructive.

The qualifying forms protect exactly this: the current root and everything reachable from it, and every unreachable object written in the last two weeks, which covers the candidates of every running publication. They do not protect the objects of a root that was written more than two weeks ago and is replaced while an operation is reading it. A snapshot reads the store in several Git processes ([snapshot](../../lib/050-the-snapshot.sh)), so an ordinary running client can hit that window, not only a paused one. The operation then fails closed with exit 2: `store-read` for a reader and usually for a writer, or `store-write` if a writer hits it while building its candidate ([state tree](../../lib/045-state-tree.sh)). It publishes nothing, grants nothing, and can be retried against the current root. A `with` wrapper is the exception: its verification and cleanup reads run after its reservation was published ([with](../../lib/160-with.sh)). If one of those reads fails, the wrapper exits 125 (`with-failed`) and can leave its reservation in place until its TTL expires ([wrapper lifetime](../wrapper-lifetime.md)). That is still safe, because nothing conflicting is granted, but the caller should release the reservation explicitly rather than retry on exit 2. They can also refuse a write briefly: `gc` packs refs and may hold `refs/locks/state.lock` for a moment, so a writer that collides with it can exit 2 after its six attempts, with the store's data intact. Git states that these mitigations reduce the risk but are not a complete solution ([git-gc notes](https://git-scm.com/docs/git-gc#_notes)).

An online protocol must close the race between selecting a snapshot and publishing its pin, and must retire pins of crashed or paused readers. This record does not specify one. A later decision that adopts one needs its own design issue, and git-stunts/locks#80 gains an edge to it.

## Durability

Two properties are separate:

- **Atomic publication.** A publication is one `update-ref --no-deref --stdin` transaction that updates or creates the root against its expected value ([transition plan](../../lib/060-the-transition-plan.sh)). Other processes see the old root or the new root, never a mixture. A process killed at any point leaves either the old root or the new one. Its candidate objects, if any, are garbage that grants nothing ([state protocol](../state-protocol.md#read-plan-publish)). A process killed while Git holds `refs/locks/state.lock` can also leave that lock file behind; that includes a writer killed during `update-ref` and a maintenance `gc` killed while it packs refs. The root is still intact and readable, but every later publication makes at most six attempts with the same candidate, exits 2, and leaves the lock in place. Writes then fail closed until an operator establishes that the writer has stopped and removes the lock ([store failures](../store-errors.md)).
- **Power-loss durability.** Git writes the data, but only fsync makes it survive an unclean system shutdown. Store Git ignores system and global configuration and reads only the store's own configuration ([store trust](../store-trust.md)). New stores are created with no configuration beyond Git's defaults ([store initialization](../../lib/040-the-store.sh)). Git's platform default is equivalent to `core.fsync=committed,-loose-object`: loose objects and references are not hardened, and the store writes both on every publication. On macOS the default `core.fsyncMethod` is `writeout-only`, which Git says may not be durable after a system crash ([git-config](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corefsync)).

The supported crash model is a **process crash**: kill, out-of-memory termination, or an interrupted shell. An operating-system crash or a power loss is outside the model. After one, the root can roll back to an earlier state, or it can name objects that never reached the disk. A rollback loses recent reservations. Their holders' processes died in the same event, but a reservation belongs to a job identifier with a TTL, not to a process: a job whose own state survives the reboot and resumes may still believe it holds a reservation that the rolled-back root no longer contains. This record does not settle that case; git-stunts/locks#171, which selects the fencing target, must account for it. A root that names a missing or damaged object makes every ordinary command fail closed with `store-read`, because no client reports an unreadable root as free ([state protocol](../state-protocol.md#bounds-and-evidence)). Offline repair of such a store is git-stunts/locks#61. Process-level tests cannot show physical power-loss behavior, and this record claims none.

The store sets neither `core.fsync` nor `core.fsyncMethod`. Setting them per invocation would cost an fsync on every publication, and git-stunts/locks#91 has not measured that cost. An operator who needs hardening can set both in the store's own configuration, for example `core.fsync=objects,reference` and `core.fsyncMethod=fsync`; store Git honors store-local configuration. Turning hardening on by default is reversible and can follow the measurement.

Directory fsync is not adopted either. Roadmap card GL-011 asks for object, ref, and directory hardening. Making a new loose object, a renamed ref file, or a newly created store directory survive power loss also needs its parent directory flushed. The store neither does that itself nor asks Git to, and it creates the store by renaming a prepared directory without syncing the parent ([store initialization](../../lib/040-the-store.sh)). This is a deliberate choice that follows from the supported crash model: a process crash leaves the kernel's directory entries intact, so directory fsync adds nothing to it, and power loss is outside the model. Adopting directory hardening belongs with the decision to turn on `core.fsync` by default.

## Format version

A client identifies the store format from three checks, all made on every ordinary snapshot; `doctor` reads the same state diagnostically and reports findings instead ([snapshot](../../lib/050-the-snapshot.sh), [record validation](../../lib/055-record-validation.sh)):

1. **Layout.** `refs/locks/state` is the only ref under `refs/locks/`, and it is a direct ref to a tree. Any other ref there is legacy per-ref state, which ordinary commands refuse.
2. **Entries.** Every tree entry is an ordinary blob under `jobs/`, `paths/`, `dirs/`, or `sem/<name>/{meta,gen,slots/}`. Any other entry is refused as `unknown state entry`.
3. **Records.** `dirs/` entries and semaphore `gen` blobs are opaque tokens and are not decoded. Each authoritative record names its schema: `git-locks/1` for locks, `git-locks-sem/1` for semaphore capacity, and `git-locks-slot/1` or `git-locks-slot/2` for slots. A record whose schema does not match its role is refused.

The layout has no stored version label. `git-locks-state/1` appears only in the `migrated` event that offline migration prints ([migration](../../lib/185-migrate.sh)); it is not written to the store.

**Refusal.** An unsupported client refuses the whole store, not one record. Every ordinary snapshot validates every entry name and every authoritative record, and any failure is a `store-read` error with exit 2. Clients from 0.3.0 through 0.7.x expect blobs at per-record refs and check that every object a ref names is a blob, so they reject the tree root. Clients 0.1.x and 0.2.x do not refuse: they have no object-type check, so they read the root as an unrecognized record, report locked paths as free, and grant conflicting claims. The stricter record checks first shipped in 0.3.0 (commit `a2de844`). A 0.8.0 client rejects a `git-locks-slot/2` record with `expected schema git-locks-slot/1` ([README](../../README.md), [CHANGELOG 0.9.0](../../CHANGELOG.md)).

**Offline migration.** A layout change follows the 0.8.0 procedure: stop all clients, back up, repair with the old client, run `git locks migrate --offline`, then run `git locks doctor`. Migration validates the old state with doctor, preserves record object IDs, and creates the root while deleting the legacy refs in one transaction. Re-running it on a migrated store returns the same root ([upgrade](../state-protocol.md#upgrade)). A record schema change needs no migration when, as in 0.9.0, the new schema is written only when a caller uses the new feature. Any new field, and any new meaning for an existing field, needs a new schema label, so that an older client refuses the record instead of misreading it.

**Rollback.** A rolled-back client reads the store only while the store contains nothing it rejects:

- 0.9.0 to 0.8.0: readable while the root holds no `git-locks-slot/2` record. Weighted slots appear only for counts above one ([semaphores](../../lib/170-semaphores.sh)). A released weighted slot leaves the root. An expired one stays until the next successful acquisition on its semaphore, or a successful `git locks sem release` of an existing slot there (not a `with` wrapper's cleanup, which deletes only its own slot), evicts it, or until `sem delete`. A capacity refusal or a release that finds nothing evicts nothing.
- 0.8.0 to 0.3.0 through 0.7.x: not readable; those clients refuse the store. There is no reverse migration; restore the backup taken before migration.
- Any version to 0.1.x or 0.2.x: unsafe. Those clients silently ignore the root and grant claims that conflict with live reservations. "Stop all clients" before migration or maintenance includes them, and they must never run against a current store.

**Decision.** Keep the per-record schemas and the closed entry set as the format identification for now. Require the next layout change, whether git-stunts/locks#62's prefix layout, a history ref from git-stunts/locks#79, or the Rust core's format in git-stunts/locks#73, to introduce an explicit store-format marker as part of its offline migration. Adding a marker now would be a breaking change in its own right, because current clients refuse an unknown entry, and nothing needs it yet.

**Object format.** New stores stay SHA-1 (`init -q --bare --object-format=sha1 --template=` in [store initialization](../../lib/040-the-store.sh)). Existing SHA-256 stores keep their format, and the state-coherence test claims and releases in one; its `gc` check runs on a SHA-1 store only. The reason to keep SHA-1 is the Rust core: the [native-library audit](../native-library-audit.md) found experimental SHA-256 gates in libgit2 and its Rust binding. Changing the default cannot be undone for stores already created, so it waits for a library with demonstrated SHA-256 parity.

## Growth bound

The bound is stated so that git-stunts/locks#80 can assert it directly.

After maintenance on a dedicated store with all clients stopped and a prune horizon of `now`:

1. `git count-objects -v` reports `count: 0` (no loose objects) and `garbage: 0`.
2. The object count, `in-pack`, equals `git rev-list --objects refs/locks/state | wc -l`, the objects reachable from the root.
3. For a fixed workload (a fixed set of job names, paths, directory prefixes, and semaphores) run in a fixed sequential order, the count after maintenance is the same for every cycle count N ≥ 1. Other orders, including concurrent runs that produce failed candidates, can give a different count, because each `dirs/` entry names the last record that touched it; every run stays within the bound below.

The reachable set is bounded by the root's contents, not by its history. In stores the tool wrote, entries under `jobs/`, `paths/` and `dirs/` are flat (`paths/<hash>`, `dirs/<hash>`); the snapshot does not enforce this for `dirs/` names, so a hand-edited store can exceed the bound. For stores the tool wrote, the reachable count is at most `5 + 4S + L + D`:

- 5: the root tree and at most four top-level subtrees (`jobs`, `paths`, `dirs`, `sem`).
- 4S: for each of S semaphores, its tree, its `slots` tree, and its `meta` and `gen` blobs.
- L: the distinct live and not-yet-removed records (lock records and slot records).
- D: one record per `dirs/` entry, fewer when entries share a record.

A `dirs/` entry exists for every directory prefix that any claim ever reserved or passed through, and release never removes it. D therefore grows with the number of distinct directories, never with the number of cycles. This term is a known part of the bound, and it depends on git-stunts/locks#62's decision about the production prefix layout. Under the current layout, git-stunts/locks#80 may retire `dirs/` entries through an ordinary expected-root publication, which lowers D; the bound holds either way.

In `self` mode the store shares the project's object database. The bound then applies to the objects reachable from `refs/locks/state` alone, and maintenance must not remove the project's own objects.

**Probe.** A one-off probe ran in the guarded Docker worker (Git 2.39.5) against fresh dedicated stores built by `bin/git-locks` at the baseline. It created semaphore `gpu` with capacity 3, ran N cycles of claim, extend, release, semaphore acquire and semaphore release, then ran `git gc -q --prune=now` with no client running. To rerun it, save this script in the checkout as an untracked file, for example `probe.sh`, and run `python3 scripts/docker-run.py bash probe.sh`; the worker copies untracked files into its sandbox.

```bash
#!/usr/bin/env bash
set -euo pipefail
L=/work/source/bin/git-locks
measure() { # cycles
  local s="/tmp/m$1.git" n
  export GIT_LOCKS_STORE="${s}"
  "${L}" sem create gpu --capacity 3 >/dev/null
  for ((n = 0; n < $1; n++)); do
    "${L}" claim --job j --holder h src/a/x.md docs/ >/dev/null
    "${L}" extend --job j --ttl 600 >/dev/null
    "${L}" release --job j >/dev/null
    "${L}" sem acquire gpu --job w --holder h >/dev/null
    "${L}" sem release gpu --job w >/dev/null
  done
  printf 'cycles=%s reachable=%s\n' "$1" "$(git --git-dir="${s}" rev-list --objects --all | wc -l)"
  printf '  before gc: %s\n' "$(git --git-dir="${s}" count-objects -v | tr '\n' ' ')"
  git --git-dir="${s}" gc -q --prune=now
  printf '  after gc:  %s\n' "$(git --git-dir="${s}" count-objects -v | tr '\n' ' ')"
  printf '  reachable after gc: %s\n' "$(git --git-dir="${s}" rev-list --objects --all | wc -l)"
  printf '  config: %s\n' "$(git --git-dir="${s}" config --list --local | tr '\n' ' ')"
  printf '  logs dir: %s\n' "$([[ -d "${s}/logs" ]] && echo present || echo absent)"
  git --git-dir="${s}" ls-tree -r --name-only refs/locks/state | sed 's/^/  entry: /'
}
git --version
measure 1
measure 10
measure 40
```

| Cycles N | Loose objects before maintenance | Objects after maintenance (`in-pack`) | Reachable from the root | Loose after |
| --- | --- | --- | --- | --- |
| 1 | 25 | 7 | 7 | 0 |
| 10 | 205 | 7 | 7 | 0 |
| 40 | 805 | 7 | 7 | 0 |

Each cycle of five publications left 20 unreachable loose objects, which is the unbounded growth without maintenance. After maintenance the count was 7 at every N: the root, `dirs`, `sem` and `sem/gpu` trees, the `meta` and `gen` blobs, and one released record that all three `dirs/` entries (`src/`, `src/a/`, `docs/`) still name. The bound gives `5 + 4·1 + 0 + 3 = 12`. The store had no `logs/` directory and no configuration beyond `core.repositoryformatversion`, `core.filemode` and `core.bare`.

## JSON OIDs and empty parents are not reachability

Git follows only object edges and refs. An object ID written as text, whether in a JSON field, a record blob, or a process's memory, does not keep that object alive. An empty commit used as a common parent does not keep its children alive either, because a parent has no edge to its children.

The committed [SHA-1/SHA-256 GC experiment](../studies/hierarchical-intentions/README.md#gc-experiment-an-empty-parent-is-not-a-retention-root) shows both. In each hash format, with a ref on the newer of two sibling commits that share an empty parent, `git gc --prune=now` removed the older sibling and its unique tree. It also removed a commit whose ID the harness held only as a string in memory. The experiment never stored an ID inside a JSON blob; that case follows from the same rule, because Git does not parse blob contents for reachability. Only a parent edge from the referenced commit retained the older state ([result](../studies/hierarchical-intentions/evidence/result.json): `empty_parent_does_not_retain_sibling`, `unpublished_candidate_pruned`, and `reachable_parent_chain_retains_old` are true for `sha1` and `sha256`). The production root is a tree and cannot have a parent at all.

## Reflog

The store does not enable `core.logAllRefUpdates`. Store Git ignores global configuration, and a bare repository defaults to no reflog. Even `true` would not log the root, because Git creates logs automatically only for `refs/heads/`, `refs/remotes/`, `refs/notes/`, and `HEAD`; it would take `always`.

A reflog would not deliver history (git-stunts/locks#9). `transact` passes no `-m` message, so entries carry only the old and new root IDs, the operating-system identity, and the time. Deleting a ref deletes its log. Logs expire after `gc.reflogExpire`. It would also defeat the growth bound: `git gc` keeps every object a reflog entry reaches, so each superseded root would survive until its entry expires, which is 30 days by default: a superseded root is not an ancestor of the current one, so `gc.reflogExpireUnreachable` applies rather than the 90-day `gc.reflogExpire`. A project in `self` mode that sets `core.logAllRefUpdates=always` gets this retention for its store root as well. The setting only decides whether Git creates a missing log: if `logs/refs/locks/state` already exists, for example from an earlier `always` setting or a manual edit, Git keeps appending to it with the setting off or unset. Such a file breaks growth conditions 2 and 3 until it is removed with every client stopped.

## Scenarios

| Scenario | What happens under this contract |
| --- | --- |
| Paused reader | A reader stops after reading root R1, and later writers publish R2. R1's unique objects are unreachable. Default-grace maintenance keeps them only while they are younger than two weeks, counted from when each object was last written, not from when R1 was superseded; on an idle store whose R1 is older, default `gc` can remove them at once. Destructive maintenance requires the reader to be stopped first. If a reader resumes after its objects are gone, its next read fails closed with `store-read`. A writer in the same position cannot publish: either it cannot read R1 to build its candidate, or its root comparison against R1 fails and it replans from the current root. |
| Failed candidate | The losing writer's candidate tree and record blobs are never referenced. They stay unreachable (loose, or after a `gc` on Git 2.41 or later, in a cruft pack, which is the default there) until maintenance removes them after the grace period, or at once under quiescence. They never grant a reservation. |
| Rollback | A downgraded client refuses the whole store while it holds a record or layout the client does not know, and reads it otherwise. See the rollback rules under Format version. |
| Crash | A killed process leaves the old root or the new one, plus garbage. If a writer was killed during `update-ref`, or a maintenance `gc` while packing refs, a stale `refs/locks/state.lock` can remain: reads still work, writes fail closed with exit 2 until an operator confirms the writer has stopped and removes the lock ([store failures](../store-errors.md)). A power loss can roll the root back or leave it naming missing objects; the store then fails closed until offline repair (git-stunts/locks#61). |

## Evidence and limits

The baseline is the commit in frontmatter, `15d5aa9`, the `v0.9.0` release tag on `main`. Source citations describe static inspection at that commit.

- [`create_store`](../../lib/040-the-store.sh) initializes with `--object-format=sha1 --template=` and per-invocation `-c core.hooksPath=/dev/null -c core.fsmonitor=false`; `store_git` sets `GIT_CONFIG_NOSYSTEM=1` and `GIT_CONFIG_GLOBAL=/dev/null`.
- [`transact`](../../lib/060-the-transition-plan.sh) publishes with `update-ref --no-deref --stdin` and adds only `core.filesRefLockTimeout=0` and `core.packedRefsTimeout=0`.
- [`snapshot`](../../lib/050-the-snapshot.sh) refuses every ref under `refs/locks/` other than the root, and [`validate_snapshot`](../../lib/055-record-validation.sh) refuses unknown entries and schemas.
- [`plan_sem_acquire`](../../lib/170-semaphores.sh) writes `git-locks-slot/2` only for counts above one.
- [Offline migration](../../lib/185-migrate.sh) prints `git-locks-state/1` and writes no marker.
- [`test/state-coherence.py`](../../test/state-coherence.py) checks current-state retention through `git gc --prune=now` on a SHA-1 store, and claim and release on a SHA-256 store.
- [Store failures](../store-errors.md) document the bounded retry and fail-closed exit on a persistent `refs/locks/state.lock`.
- Git's [`git repack -A`](https://git-scm.com/docs/git-repack#Documentation/git-repack.txt--A), [`gc.pruneExpire`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-gcpruneExpire), [`core.fsync`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corefsync), and [`core.logAllRefUpdates`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corelogAllRefUpdates) documentation, read for Git 2.56. The probe's Git was 2.39.5. The prune, fsync and reflog defaults cited here are the same in both; `gc.cruftPacks` is not: it defaults to true from Git 2.41, so `gc` there collects unreachable objects into a cruft pack instead of leaving them loose.

The growth probe ran sequential CLI cycles. It did not inject failed candidates, interleave writers, or measure bytes. git-stunts/locks#80 owns the churn fixture with failed candidates, and git-stunts/locks#91 owns load measurement. No test here exercises power loss.

## Implementation boundary

git-stunts/locks#80 implements maintenance against this record. It must refuse without an explicit quiescence assertion. Before any `gc` or `repack`, it must take a full validating snapshot, or require a clean `doctor`, and refuse with exit 2 on `store-read`; that is how it recognizes an unsupported store format while no store-level marker exists. It must use the `now` horizon, plain `prune`, or `repack -a -d` only under the quiescence assertion, and assert the three growth conditions above for SHA-1 and SHA-256 stores. In `self` mode it must either preserve every object and ref outside `refs/locks/` or refuse.

git-stunts/locks#73 must keep the three format checks, refuse unknown schemas and entries, and keep SHA-1 as the default for new stores. The first layout change it makes introduces the store-format marker through offline migration.

Changing the grace period, the quiescence rule, or the format rules after git-stunts/locks#80 or git-stunts/locks#73 implements them needs a versioned CHANGELOG entry.
