# State integrity and recovery

A coherent root can still contain inconsistent records after a bad import,
manual edit, or an older implementation's bug. A single root comparison does
not establish that its contents satisfy the reservation rules.

Before rendering reservations or planning a mutation, git-locks checks:

- Every job's path has an index entry pointing at that exact job record.
- Every path index is accounted for by an existing job and one of its paths.
- Parents exist, have the same holder as their children, and form no cycle.
- Each semaphore has capacity metadata and a generation token; its live slots
  do not exceed that capacity.
- Live paths owned by different jobs do not overlap through a prefix.
- The root contains only recognized logical entry types and decodable authority.

All checks use one immutable snapshot and one lease-clock sample. Path hashes
are computed with one Git invocation per uncached batch, using private temporary
files and numeric filenames streamed on stdin. This avoids one Git subprocess
per record and command-line limits; checked hashes are reused by the planner.
Family traversal visits each parent edge once. Prefix checks look up path
ancestors rather than comparing every pair of paths.

An inconsistency produces a structured `store-read` error and exit 2, before
reservation output, new objects, publication, or wrapped-command launch. This
applies to queries and to ordinary release and sweep commands as well as
acquisition. They do not infer which damaged index should win or silently repair
the store. `store`, help, version, and schema do not interpret reservations.

Expiry alone is allowed. A parent can expire while its child remains stored;
ordinary sweep must still be able to remove that family. Expired semaphore slots
do not consume capacity. A single job may claim both a prefix and paths beneath
it. Historical directory tokens and semaphore generation contents remain opaque.
Clock changes can affect which reservations count as live; a resulting live
conflict is refused at the observed clock.

## Diagnosis and recovery

`doctor` reads the same immutable state but continues to report findings for a
damaged store. Its `path-overlap` finding names conflicting live prefixes.
Diagnosis never repairs state. An expired parent is a diagnostic finding even
though it is not structural damage and normal sweep remains permitted.

A healthy store is not proof that a writer can operate on it. `doctor` therefore also lists operational impediments in the `operational` field of its summary line, separately from its findings: they change neither `healthy` nor the exit status, and a healthy store with nothing in the way reports `"operational":[]`. Each entry has a `check`, a `subject` relative to the store, a `detail` and a `basis`, in this order of checks:

- `lock-file`, basis `observed`: a Git lock file exists at `refs/locks/state.lock` or `packed-refs.lock`. A writer may hold it right now, or one may have stopped without finishing; `doctor` reads only whether the path exists, never its owner or age, and never removes it. With every client stopped, `recover --offline` removes `refs/locks/state.lock`, and `packed-refs.lock` in a dedicated store; it refuses `packed-refs.lock` in `self` mode, where the repository's own Git may hold it (see below).
- `access`, basis `inferred`: the caller's permission checks deny write or search on the store directory (subject `.`), `objects`, existing `objects/<two hex digits>` fan-out directories, `refs` or `refs/locks`, so a writer that creates files there would fail. This is an inference from permissions, not a guarantee in either direction: ACLs, mounts and network filesystems can decide differently, and a store that passes can still refuse a later write.
- `hook-executable`, basis `observed`: one entry per executable hook in the summary's `hooks` report ([store trust](store-trust.md)). git-locks never runs it; other Git commands that write the store may.

`doctor` makes no write to find these: no object, ref, lock file or probe file.

The [offline recovery decision](decisions/offline-recovery.md) states which damage an offline repair may fix and which it must refuse. A repair may only remove reservations that have already expired, rebuild the path index from valid job records that do not conflict, and remove stale Git lock files. It never infers an owner. Any repair requires every client to be stopped and a verified byte-preserving backup first. Every ordinary command keeps refusing a damaged store as described above; only the offline procedure below writes to one.

### Offline recovery

1. Stop every client of the store on every host: readers, writers, `with` wrappers and their cleanup, semaphore users, schedulers that could retry, and every client version. In `self` mode that includes the project's own Git commands that update or pack refs, and its automatic and scheduled maintenance. Do not run pruning maintenance (`gc`, `prune`, `git maintenance run`) while any client runs ([storage lifecycle](decisions/storage-lifecycle.md#quiescence)).
2. Run `git locks recover --offline --backup <dir>`. `--offline` is your assertion that step 1 is done; without it the command exits 2 before it reads or creates anything. `<dir>` must not exist and must not be inside the store, but its parent directory must already exist; `<dir>.receipt.json` must not exist either.
3. Read the result:
   - `{"event":"recovery","status":"clean",...}`, exit 0: nothing to repair: the plan is empty and `doctor` has no finding but `parent-expired`. Nothing was copied or written. A store whose only `doctor` findings are `parent-expired` is clean; ordinary `sweep` removes those families.
   - `{"event":"refused","reason":"recovery","class":...}` lines on stderr, exit 1: the store holds damage the decision refuses, or the backup could not be made (including when `du` or `df` cannot measure the store or the free space). `class` names the reason and `subject` the entry. When the refusal comes before the backup, the store, its objects and its refs are unchanged and no backup or receipt exists. A `backup` refusal leaves any partial copy at `<dir>` for inspection.
   - Two `recovery` receipt lines on stdout, `pending` then `repaired`, exit 0: the store was repaired. `repaired_root` is the new root, or the old one when only lock files were removed.
4. Run `git locks doctor` and resume clients only when it is healthy, or reports only `parent-expired`.

The procedure classifies and plans every entry change first, and refuses before any backup if anything is ambiguous, outside the repairable classes, or contradictory. Otherwise it copies the whole Git directory of the store (in `self` mode, the project's Git directory; for a store selected through a symbolic link, the directory it resolves to) to `<dir>` with paths, bytes, permission bits and symbolic links preserved, compares the two trees, and refuses on any difference or on a special file. It then writes the receipt `<dir>.receipt.json` by rename with status `pending` and prints it, checks that the refs listed before it read the store and its lock files (name, inode, modification time, size and content) are unchanged, removes the allowed lock files, builds one successor tree, publishes it with the root it read as the expected old value, runs the `doctor` checks, and rewrites the receipt as `repaired`. The receipt records the store, the backup, the root read, the backup's file and byte counts, the object id of its manifest, and the repaired classes.

| Damage | Outcome |
| --- | --- |
| A lock or slot record that fails validation, such as one written by 0.3.0 or earlier without `acquisition`, with one `expires:` line at or before the clock, which no other job names as parent | Repaired: every `jobs/`, `paths/` and slot entry naming it is removed; a removed slot also replaces its semaphore's generation token. `dirs/` tokens stay. |
| The same record while it may be live, or with a child | Refused, class `malformed-record` |
| Path index entries missing, pointing at the wrong record, or naming a current record that does not list the path | Repaired from the valid job records |
| A path entry whose record no job names, once that record has expired | Repaired: removed |
| The same orphan while its record may be live, two job records listing one path, or overlapping live prefixes | Refused, class `ambiguous-ownership` |
| `*.lock` files under `refs/locks/`, and `packed-refs.lock` in a dedicated store | Repaired: removed |
| Any other lock file, including `packed-refs.lock` in `self` mode | Refused, class `lock-residue` |
| A root, subtree or record object that cannot be read | Refused, class `missing-object` |
| Legacy per-record refs beside the root | Refused, class `incomplete-migration` |
| Family, semaphore metadata, generation or capacity damage, a job entry naming another job, an unknown entry, a damaged semaphore `meta` record | Refused, class `other` |
| A legacy per-ref store with no root | Exit 2 with the existing `migrate --offline` message; follow the [upgrade](state-protocol.md#upgrade) |

If a writer moves the root or creates a lock file after the backup, the procedure refuses with class `concurrent-writer`, publishes nothing, and rewrites the receipt as `refused`. A receipt left at `pending` means the procedure was interrupted between the backup and the end of the repair: count it as failed. Because publication is one compare-and-swap, the store then holds either the receipt's `root`, in which case nothing was published, or the repaired root. To tell which, read the root with `git --git-dir=<store> rev-parse --verify --quiet refs/locks/state` and compare it with the receipt's `root`: equal means nothing was published; when the receipt's `root` is `null` and the ref is still absent, nothing was published either. `git locks doctor` then tells you whether the store it holds is healthy, not whether the repair was published. Lock files removed before the interruption stay removed; the backup still holds them. A receipt rewritten as `failed` (exit 2) means a write or the post-repair `doctor` check failed; restore the backup as below.

### When recovery refuses, and rollback

For every class the procedure refuses, the operator stops all users of the store, preserves a backup, and uses doctor's findings to identify the affected records and indexes. Any deliberate replacement must rebuild a mutually consistent set of entries and pass `doctor` before clients resume. Restoring an earlier root or a backup is a manual operation, not a repair: it can erase reservations granted since the backup or bring back released ones. The backup `recover` takes is a copy of the damaged store, so restoring it brings the damage back. The decision's [restore and rollback](decisions/offline-recovery.md#restore-and-rollback) rules state how to verify a restore and what it cannot promise, and [when the procedure refuses](decisions/offline-recovery.md#when-the-procedure-refuses) lists the ways out. There is no automatic or online repair and no background service.

The recovery suite [`test/store-recovery.py`](../test/store-recovery.py) replays every fixture of the decision on SHA-1 and SHA-256 stores, plus a `self`-mode store, an interrupted repair, a writer that moves the root, and a backup copy that fails. It cannot show power loss during the copy or a full disk, and statements about lock files assume Git's files ref backend.

The Docker regression constructs damaged trees independently with `mktree`.
Twelve corruption modes are checked against sixteen query/mutation entry points,
with unchanged root/object storage and no command launch as the oracle. Doctor
must diagnose each fixture. Positive controls cover ordinary expiry, sweep,
capacity after slot expiry, and overlap owned by a single job.
