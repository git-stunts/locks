# State trees and publication

The runtime is Bash and Git. There is no daemon, service, database, or external
mutex. Every writer uses Git's conditional ref update on the same authority:

```mermaid
flowchart TB
    R["refs/locks/state<br/>direct mutable ref"] --> T["State tree<br/>immutable object"]
    T --> J["jobs/ tree"]
    T --> P["paths/ tree"]
    T --> D["dirs/ tree"]
    T --> S["sem/ tree"]
    J -->|"alice-report"| B["Reservation blob<br/>job, holder, acquisition, expiry, paths"]
    P -->|"path hash"| B
    D -->|"prefix hash"| DG["Directory generation blob"]
    S -->|"gpu"| G["gpu/ tree"]
    G -->|"meta"| M["Capacity blob"]
    G -->|"gen"| SG["Semaphore generation blob"]
    G -->|"slots"| SL["slots/ tree"]
    SL -->|"job id"| SB["Slot blob"]
```

The `jobs/alice-report` and `paths/<path-hash>` entries reference the same reservation blob.
Git tree and blob objects are immutable. The state ref points to a tree, not a commit.

These are tree entries, not independently mutable refs. The logical entry names
still appear as `refs/locks/...` in internal plans and doctor findings. Only
`refs/locks/state` exists physically in the namespace. Records keep their
existing schemas and acquisition identities.

For possible native-library, tree-index, notification, maintenance, and fencing
extensions, see [Git-backed design options](design-options.md). That discussion
distinguishes proposed behavior from this protocol's current guarantees.

## Record formats

Each authoritative entry is a blob of UTF-8 header lines, `key: value`, one per line, with no NUL byte. A lock record ends with a `paths:` line followed by one stored path per line. The `schema` field names the format, and it must match the entry's role. `dirs/` entries and semaphore `gen` blobs are opaque tokens and are never decoded ([storage lifecycle](decisions/storage-lifecycle.md)).

| Schema | Entries | Fields |
| --- | --- | --- |
| `git-locks/1` | `jobs/<job>` and every `paths/<hash>` of its paths | `schema`, `job`, `holder`, `claimed`, `expires`, `family`, `acquisition`; optional `parent` and `note`; then `paths:` and at least one path |
| `git-locks-sem/1` | `sem/<name>/meta` | `schema`, `semaphore`, `capacity` (at least 1), `created` |
| `git-locks-slot/1` | `sem/<name>/slots/<job>` holding one slot | `schema`, `semaphore`, `job`, `holder`, `claimed`, `expires`, `acquisition`; no `count` |
| `git-locks-slot/2` | `sem/<name>/slots/<job>` holding COUNT slots | the `git-locks-slot/1` fields plus `count`, from 2 through 4,294,967,295 |

A semaphore's live count is the sum of its live slots' counts, where a `git-locks-slot/1` record counts as one. The Bash reference writes `git-locks-slot/2` only for a count of 2 or more ([weighted semaphore admission](decisions/weighted-semaphore-admission.md)). `job`, `semaphore` and `parent` follow the job-id grammar; `holder` and `acquisition` are nonempty single lines and `note` a single line ([acquisition identifiers](decisions/acquisition-identifiers.md)). `family` may be absent from records older clients wrote and then reads as 0.

Numeric fields (`claimed`, `expires`, `family`, `capacity`, `created`, `count`) are decimal digits with a value from 0 through 9,223,372,036,854,775,807, within each field's own range. Leading zeros are accepted and read as the decimal value they spell: a stored `count: 02` is a weight of 2, and every output line reports the canonical value. Writers write canonical decimals without leading zeros. This is the rule the Bash reference has always applied, and it matches the command line, where `--sem 'pool*02'` requests two slots.

Every reader refuses the whole store with `store-read`, exit 2 (`doctor` reports a finding instead), when an entry's record is not valid UTF-8, has a duplicate key or a line that is not `key: value`, names another schema, lacks a required field, or has a field outside its rule, including a `git-locks-slot/1` record with a `count` and a `git-locks-slot/2` record without one or with a count outside its range. The Bash reference ignores a header key it does not use, so a new field or a new meaning for an existing one needs a new schema label: an older client then refuses the record instead of misreading it. `test/output-contract.py` checks the weighted-slot rows and the leading-zero rule against `bin/git-locks`; `test/test.sh` and `test/acquisition-identity.py` cover the other malformed records.

Writers store each path once. Readers accept a repeated path line in an otherwise valid lock record. When a release counts a job's matching path index entries in `released.paths`, each entry contributes once even if the job record lists its path several times ([#242](https://github.com/git-stunts/locks/issues/242)).

## Read, plan, publish

1. Read the root OID. Reject legacy refs, a non-tree root, unreadable objects,
   symbolic authority, invalid tree entries, malformed authoritative records,
   and inconsistent indexes or ownership relationships. See [state integrity](state-integrity.md).
2. Read all entries and blobs through that immutable OID. Membership, absence,
   capacity, ancestry, and path overlap now refer to the same state.
3. Plan the operation against those entries. Verify each plan expectation
   against its snapshot, including the combined expectations of a batch.
4. Load the old tree into a private temporary Git index. Apply entry changes
   and write the successor tree. Git reuses identical blobs and subtrees.
5. Publish with `update refs/locks/state <new> <observed>` in `update-ref --no-deref --stdin`;
   first publication uses `create`. Report success only after publication.
6. On a competing publication, discard the snapshot and replan within the retry
   bound. Unpublished candidate objects never grant a reservation.

Permission failures and other operational errors exit 2. A busy Git ref lock
gets a short bounded retry of the same candidate; only an expected-root conflict
causes replanning. See [store failures and contention](store-errors.md).

The index is private scratch space, removed when tree construction finishes.
It is not a shared coordination file and does not replace Git's ref locking.

The root must be a direct ref. A separate `symbolic-ref --quiet --no-recurse`
check detects dangling and cyclic symbolic roots that ordinary enumeration
omits. Such stores fail with `store-read`, including in doctor and migration.
Publication also uses `--no-deref`: if a symbolic ref appears after the read,
Git must update the named root itself or refuse, without changing its target.
The same rule covers every ref command in offline migration. Direct packed
roots remain supported.

## Two workers request the same path

Both workers request `report.md` under different jobs. A's reservation stays live after its claim succeeds.
`T0`, `TA`, and `TB` identify immutable Git tree objects.
Compare-and-swap means Git changes the ref only if its current value matches the expected value.

```mermaid
sequenceDiagram
    participant A as Worker A
    participant G as Git store
    participant B as Worker B
    A->>G: Read refs/locks/state
    G-->>A: T0, report.md is free
    B->>G: Read refs/locks/state
    G-->>B: T0, report.md is free
    A->>G: Write candidate tree TA
    B->>G: Write candidate tree TB
    Note over A,B: Neither candidate grants a reservation.
    A->>G: Set state to TA, only if state equals T0
    G-->>A: Published TA, claim succeeds
    B->>G: Set state to TB, only if state equals T0
    G-->>B: Root mismatch, no publication
    B->>G: Read refs/locks/state again
    G-->>B: TA, report.md belongs to A
    B->>B: Replan, then refuse the claim
```

A root mismatch causes a new snapshot and plan, within the retry bound.
The live reservation then causes refusal.
For a disjoint path, B can build a new candidate from `TA` and retry publication.
Other writers can still change the root first.

Operational errors stop the command; they do not enter this replan loop.
The root comparison checks state, not elapsed time. It neither renews a lease nor stops work at expiry.

## Why this closes mixed membership

The old layout published several refs. A reader could observe a new generation
alongside incomplete membership, then successfully compare that generation.
The [historical study](studies/membership-observation/README.md) records actual
unsafe decisions under injected observations of that shape.

A root OID names the entire immutable tree. A reader can see the old root or the
new root, but cannot combine their descendants without changing object identity.
The publication comparison covers the complete read basis, including entries
and absences not individually mentioned in the plan. If two conflicting plans
start from one root, at most one replaces it; the other must reconsider the
winner's entire state before succeeding.

Returning to an identical root is harmless for state-based planning: all entry
bytes and acquisition identities are identical again. This is not an event
journal or a fencing counter, and does not detect intervening history that
leaves identical state.

The pattern is informed by git-warp's persistent trie and conditional writer
publication. CRDT convergence alone would not authorize exclusive reservations:
merging two successful conflicting claims cannot undo work already performed.

## Upgrade

This is a breaking storage change. Stop **all** old clients, including readers,
wrapped commands, and workers that could retry later. Back up the store. Check
and repair it using the old client's doctor, release, and sweep commands. Then:

```sh
git locks migrate --offline
git locks doctor
```

`--offline` explicitly asserts that old clients have stopped; the tool cannot
prove that no old process will wake up. Migration checks each legacy ref name
against the state tree's entry-name rule before it writes any objects or refs.
A name such as `refs/locks/dirs/a+b` is refused with exit 2 and `store-read`.
Migration runs doctor over the legacy refs and, on any finding, refuses with
doctor's output and, for a legacy per-ref store, the hint to repair with the
old client. It then validates the records and invariants,
constructs a tree preserving their OIDs, and creates the
root while conditionally deleting every observed legacy ref in one transaction.
New readers reject a mixture of old refs and a root during publication. Retrying
migration on an already migrated healthy store returns the same root.

Records written by 0.3.0 and earlier have no `acquisition`, and migration refuses them: exit 2, `store-read`, with the detail `legacy state is unhealthy; repair with the old client before migration:` followed by doctor's output, whose `record-decodes` (lock) or `sem-record` (slot) finding ends in `invalid acquisition`. Migration writes nothing. Remove these legacy records in the repair step above with a 0.3.1 to 0.7.x client: for a lock record, `git locks sweep` once it has expired, or `git locks release --job <job>` once its holder confirms the job is finished; for a semaphore slot record, `git locks sem release <name> --job <job>` once the slot has expired or its holder confirms it is finished. Do not delete refs by hand.

A store that already has a root is never sent to an old client, because 0.3.0 to 0.7.x clients reject the root: if doctor finds a problem there, `migrate --offline` refuses with exit 2, `store-read` and the detail `state is unhealthy; run git locks doctor, then git locks recover --offline --backup <dir>, or restore the store:` followed by the full output from `doctor`, which names each bad entry. Migration writes nothing. [`git locks recover --offline`](state-integrity.md#offline-recovery) repairs the damage the [offline recovery decision](decisions/offline-recovery.md) accepts and refuses the rest. A root alongside legacy refs is refused by every command, including `migrate`, and `recover` refuses it as an incomplete migration; the decision also covers restoring the backup.

Normal commands never silently import legacy state. Clients from 0.3.0 through
0.7.x expect blobs at refs and reject the new tree root, but an already running
old client may have cached a snapshot. Clients 0.1.x and 0.2.x do not reject it:
they ignore the root, report locked paths as free, and grant conflicting claims.
Never run them against a migrated store. Mixing client generations is unsupported. All clients
must use the same Git repository; independently cloned or pushed stores are
not a distributed lock service.

## Bounds and evidence

All writes contend on one root, including disjoint claims. That is the cost of
binding global invariants without a distributed coordinator. Tree objects share
unchanged subtrees, but the current Bash planner still scans all entries and
the temporary index must load the tree. The old per-ref performance numbers do
not describe this implementation.

Readers can return a coherent but already stale observation; `check` is never
permission to perform a later write. The root comparison binds data, not time:
TTL policy, clock changes, lease renewal, and stopping wrapped commands are
separate correctness concerns. Cooperating callers remain responsible for
staying within their reservation. Hostile manual edits and aggressive concurrent
object pruning are outside the publication protocol; unreadable objects fail
closed. Maintenance follows the [storage lifecycle decision](decisions/storage-lifecycle.md):
any pruning (`git gc` with any prune horizon, `git prune`, `git repack -a -d`,
or any `git maintenance run`) only after every client has stopped, and only
non-deleting repacks (`git repack -A -d`, `git repack -a -k`) beside running clients.

`test/state-coherence.py` uses real Git to check the physical single-root layout,
structural sharing, controlled conflicting/disjoint publication races,
semaphore-creation retries, invalid roots, legacy refusal, offline migration,
SHA-256 stores, case-distinct job keys, and current-state retention through GC.
`test/root-refs.py` checks damaged and symbolic roots, packed direct roots, and
symbolic indirection introduced immediately before ordinary or migration publication.
Record corruption fixtures use a separate `mktree` implementation; it is never
on the production command's PATH. Existing CLI, family model, capacity, Unicode,
and worker tests continue to exercise the real binary.

The full observation study runs in the ordinary test/CI gate. For this layout
it exhausts the two root observations for each of three domains and three name
seeds: 18 cases, plus oracle and discarded-read controls. Historical per-ref
receipts remain unchanged. Synthetic observation tests do not establish a live
Git backend schedule or constitute proof of every reservation invariant.

The root-CAS calibration deliberately removes the expected-root comparison in a
throwaway executable. The study must then fail all three stale-root domains,
including lost reservations and incomplete release receipts, rather than merely
looking for simultaneous conflicting entries in the final state.
