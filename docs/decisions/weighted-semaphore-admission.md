---
schema: "git-locks-decision/1"
id: "weighted-semaphore-admission"
status: "accepted"
issue: "https://github.com/git-stunts/locks/issues/131"
created: "2026-12-03"
decided: "on merge"
decided_by: "James Ross"
baseline_commit: "15d5aa9ef072fc8986902d9f9931fc8fd3e6da53"
---

# Weighted multi-semaphore admission

## Decision

One `git locks with` admission may claim several distinct semaphores, more than one slot of a semaphore, and path holds, all in one publication of `refs/locks/state`. The capability exists first in the Bash reference. It shipped in Git Locks 0.9.0.

James Ross adopted the capability on 2026-12-03 by merging [PR #126](https://github.com/git-stunts/locks/pull/126) into `main` at 20:31:16 UTC (merge commit `15d5aa9`) and releasing it as [0.9.0](../../CHANGELOG.md). Of the three options in [issue #131](https://github.com/git-stunts/locks/issues/131), this is the first: adopt in the Bash reference now.

This record writes down a decision already in effect. It does not reopen the choice. Only the owner merges decision records, so merging this record is the owner's acceptance that it describes the decision correctly. By the owner's ruling, the date of that merge is the decision date. The two dates differ: James Ross adopted the capability on 2026-12-03, when #126 merged; the record is accepted, and the decision dated, when this record merges.

The front matter uses the same `decided` and `decided_by` keys as [acquisition-identifiers](acquisition-identifiers.md). It has no `task`, `decision_issue`, `reviewed`, `review_commit` or `evidence_commit`: `issue` (#131) is both the task and the decision issue.

## What changed since the issue was written

Issue #131 cites PR #126 at draft head [`f6b41c4`](https://github.com/git-stunts/locks/commit/f6b41c41ea99c4a46a0e359e55f2222565b5e85d). That head proposed the capability for the Rust preview and changed the Bash CLI to demonstrate it. By the time the issue was filed, the branch had already moved past `f6b41c4`; it reached its merge head through the commits in the range [`f6b41c4..c9e4f50`](https://github.com/git-stunts/locks/compare/f6b41c4...c9e4f50): weighted refresh and publication-boundary tests, a merge of the 0.8.0 release (which brought in #128), the 0.9.0 release preparation, and two documentation commits. The PR merged at head `c9e4f50`. The draft head `f6b41c4` is an ancestor of `main`.

The design note [`docs/multi-semaphore-admission-proposal.md`](../multi-semaphore-admission-proposal.md) is on `main`, not only on the PR branch. Its status line now reads "Implemented in the Git Locks 0.9.0 release candidate."

The issue's safe intermediate state described the 0.8.0 wrapper, where a repeated `--sem` overwrote the previous one. That state no longer exists on `main`.

## Required behavior

Every row of this table is decided contract except the last, which records observed behavior.

| Input or state | Result on `main` |
| --- | --- |
| `--sem NAME` | One slot. Stored as a `git-locks-slot/1` record with no `count` field. |
| `--sem 'NAME*COUNT'`, COUNT from 2 through 4,294,967,295 | COUNT slots. Stored as one `git-locks-slot/2` record per job and semaphore, with a `count` field. |
| `--sem 'NAME*1'` | Same as `--sem NAME`: a `git-locks-slot/1` record. |
| `--sem` repeated with distinct names | Accumulates. Every named semaphore, every slot count and every path is admitted in one root publication, or none is. |
| `--sem` repeated with the same name, with or without a count | Usage error, exit 2, before store discovery. The store is not created or changed. |
| COUNT zero, above 4,294,967,295, or not a decimal | Usage error, exit 2, before store discovery. |
| Any semaphore missing or without COUNT free slots, or any path held | Refusal, exit 1. No reservation from this invocation is published and the command does not start. |
| The job already has a live job record (from an earlier path claim) and the invocation requests paths, or the job already holds a live slot on a semaphore the invocation requests | Refusal with reason `active`, exit 1. No reservation is published and the command does not start. A live slot of the job on a semaphore the invocation does not request does not cause this refusal, and neither does a live job record when the invocation requests no paths. A live job record refuses every invocation that requests paths, including paths the job does not hold. |
| Cleanup after the command exits | Releases every member of the acquisition in one publication, guarded by the acquisition identity. |
| `git locks sem acquire` on a job's live weighted slot | Refreshes it and keeps its count and acquisition. `sem acquire` has no count option. |
| `git locks sem acquire` after that slot expired | Writes a new one-slot `git-locks-slot/1` record with a new acquisition. |
| `git-locks-slot/1` record that has a `count` field | Invalid. Ordinary reads exit 2 with `store-read`; `doctor` reports it. |
| `git-locks-slot/2` record with `count` below 2 or above 4,294,967,295, or with no `count` | Invalid, as above. |
| COUNT or stored `count` with leading zeros, such as `02` | Accepted and read as the canonical value: `--sem 'pool*02'` stores `count: 2`, and a stored `count: 02` reads as 2 ([`decimal_uint`](../../lib/025-integers.sh)). This is observed behavior, not a decided rule. |

## Record format: `git-locks-slot/2`

`git-locks-slot/2` exists. It has the `git-locks-slot/1` fields plus `count`, a decimal from 2 through 4,294,967,295. A semaphore's live count is the sum of the counts of its live slots, where a `git-locks-slot/1` record counts as one.

Only the Bash reference writes it, from 0.9.0 on. It writes `git-locks-slot/2` only when the count is 2 or more, so stores used only with single slots keep the 0.8.0 record format. No Rust code that reads or writes the store exists in this repository yet.

Only the schema string protects 0.8.0 readers: a 0.8.0 client accepts a `git-locks-slot/1` record that carries `count: 2` and counts it as one slot. A weighted record must therefore keep the `git-locks-slot/2` schema.

## Readers that support only `git-locks-slot/1`

Git Locks 0.8.0 is the only released client that reads the `refs/locks/state` format and supports only `git-locks-slot/1`. Releases before 0.8.0 use the earlier ref layout and must not share a 0.8.0 or later store at all; 0.8.0 introduced offline migration for that reason.

A 0.8.0 client refuses the whole store, not only the affected semaphore, while the current root holds any `git-locks-slot/2` record. Every 0.8.0 snapshot validates every record, so `check`, `claim`, `sem show` and `sem acquire` on any semaphore or path exit 2 with a `store-read` error naming the weighted record. `doctor` exits 1 with a `sem-record` finding. A 0.8.0 `with` started while the record is present refuses with exit 2. A 0.8.0 `with` that was already running when the record appeared, and exits while it remains, reports `store-read` and then a `with-failed` event, and exits 125 even when its command succeeded. Its reservations stay held until they expire or are released, even after the weighted record leaves the root. A 0.8.0 client never counts a weighted record as one slot, so it cannot over-admit. An expired weighted record still blocks it until the record leaves the root. Once the weighted reservation is released, the record leaves the root and the 0.8.0 client reads the store again.

A weighted slot whose wrapper was killed stays in the root after it expires. A 0.9.0 client does not show it: `sem show` lists only live slots, and `doctor` reports the store healthy. The 0.8.0 error names the slot ref, `sem/NAME/slots/JOB`. Running `git locks sem release NAME --job JOB` from a 0.9.0 client removes that record, and the 0.8.0 client then reads the store again. `git locks sweep` does not remove it, and neither do `claim` or `sem acquire` on another semaphore. A later 0.9.0 `with --sem` or `sem acquire` that admits the same semaphore also removes it, because admission evicts that semaphore's expired slots ([`sem_plan_evict_expired`](../../lib/170-semaphores.sh)). Because 0.9.0 cannot show such a slot, check before letting a 0.8.0 client use the store again: run 0.8.0 `doctor`, or admit each semaphore listed by `git locks sem list` once from 0.9.0 with `git locks with --sem NAME --job JOB --holder HOLDER -- true`.

The 0.8.0 behavior was observed on 2026-12-03, not just read from the code. The check created a store with the 0.9.0 CLI built from `15d5aa9` (`v0.9.0`), admitted `with --sem 'pool*2'`, and ran the CLI from tag `v0.8.0` inside the wrapped command. It then ran `with` with `--sem pool --sem pool`, with `pool*0`, and with `pool*1`. The results matched this section and the behavior table above. No test in the suite runs a 0.8.0 binary, because the Docker test worker copies source without release history. Cross-implementation fixtures belong to [#149](https://github.com/git-stunts/locks/issues/149).

## Upgrade order for clients sharing a store

1. Upgrade every client that reads or writes the shared store to 0.9.0 or later. That includes scripts and integrations that call `git locks`.
2. Wait for every `git locks with` started by a 0.8.0 client to exit, or stop it. A 0.8.0 `with` that exits while a weighted record exists exits 125 even when its command succeeded, its reservations stay held, and a retry with the same job is refused as `active`. Clear such stranded reservations from 0.9.0 with `git locks release --job JOB`, plus `git locks sem release NAME --job JOB` for each semaphore the job held.
3. Then start using `--sem 'NAME*COUNT'` with a count of 2 or more.

Plain `--sem NAME` and repeated `--sem` with distinct names write only `git-locks-slot/1` records, so a store they write stays readable by 0.8.0 clients. A 0.8.0 client silently ignores every `--sem` except the last, so it runs the command without holding the other semaphores. Run an invocation with repeated `--sem` only through 0.9.0 or later. A future Rust reader of a shared store must accept `git-locks-slot/2` before any client writes a weighted slot to that store.

## Reversibility

Removing the capability later would need two things. First, no `git-locks-slot/2` record may remain in any shared store's current root. Releasing the weighted reservation removes its record; the 0.8.0 client then reads the store again. Second, a deprecation of the syntax `NAME*COUNT`, which is now public input. Readers read only the current root, so a record that has left it affects no reader. This corrects #131, which says reversal needs a migration that rewrites or removes weighted records: releasing the weighted reservations is enough.

## Options considered

| Option | Consequence | Disposition |
| --- | --- | --- |
| Adopt in the Bash reference now | PR #126 merges. `git-locks-slot/2` joins the contract that #74 freezes. The Rust planners, semaphore port and admission API implement it. Weighted records make 0.8.0 clients refuse the store. | Chosen; merged and released in 0.9.0. |
| Adopt in the Rust preview only | PR #126 becomes a design note. The Bash reference keeps one slot per invocation. Parity in #153 excludes the capability. | Not chosen. |
| Defer | PR #126 closes. One slot per invocation remains. A repeated `--sem` becomes a usage error or stays a documented overwrite. Taskalisk acquires meters by other means. | Not chosen. |

The roadmap does not require a second large Bash refactor and retains small reference fixes. This decision adds a feature to the reference instead. A record format change touches the Bash reference, the frozen contract and the Rust port at once. Landing it in the reference before the freeze gives the contract and the Rust port one target. The motivating requirement is Taskalisk's dispatch batch, which needs one admission for an exclusive hold set and a count per meter ([flyingrobots/taskalisk#187](https://github.com/flyingrobots/taskalisk/issues/187)).

## Consequences for other work

- [#74](https://github.com/git-stunts/locks/issues/74), output contract freeze: the `count` field on `sem show` slots and on `acquired` events belongs in the frozen output; that field is already in [`schema/git-locks.schema.json`](../../schema/git-locks.schema.json). The stored slot formats, `git-locks-slot/1` and `git-locks-slot/2`, are not yet specified field by field: the output schema does not cover stored records, [`docs/state-protocol.md`](../state-protocol.md) describes the slot tree but not the record fields, and this record and the design note describe `git-locks-slot/2` only in prose. The freeze should state both formats, including that a `git-locks-slot/2` record without `count` is invalid and whether a stored `count` with leading zeros stays valid.
- [#169](https://github.com/git-stunts/locks/issues/169), input contract freeze: freeze `--sem <name[*count]>` as repeatable for distinct names. A duplicate name is a usage error, and the count runs from 1 through 4,294,967,295. The Bash reference accepts leading-zero counts such as `02` and normalizes them; this freeze and #74 should decide whether non-canonical decimals stay valid, on the command line and in stored records.
- [#132](https://github.com/git-stunts/locks/issues/132) and [#149](https://github.com/git-stunts/locks/issues/149), Rust semaphore planning and capacity: decode both slot formats, sum counts, and reject at least the invalid forms in the first table.
- [#14](https://github.com/git-stunts/locks/issues/14), Rust admission: admit paths and weighted slots for several semaphores in one publication with the same refusal and cleanup rules. The design note names [GL-045](../tasks/GL-045.md) for supervision.
- [#153](https://github.com/git-stunts/locks/issues/153), parity: the capability is in scope, not a deliberate Rust-only difference.

## Evidence

The source baseline is the commit in the front matter.

- [`lib/000-prelude.sh`](../../lib/000-prelude.sh) defines `SLOT_SCHEMA`, `WEIGHTED_SLOT_SCHEMA` and `SLOT_COUNT_MAX`.
- [`add_wrapper_semaphore`](../../lib/160-with.sh) parses each `--sem`, checks the count, and refuses a duplicate name. [`with_acquire_once`](../../lib/160-with.sh) plans every path and semaphore and publishes them in one `transact`.
- [`plan_sem_acquire`](../../lib/170-semaphores.sh) writes `git-locks-slot/2` only for a count above one and keeps a live slot's count on refresh.
- [`validate_record`](../../lib/055-record-validation.sh) accepts both formats and rejects a `count` on a version-one record. [State invariants](../../lib/057-state-invariants.sh) and [doctor](../../lib/175-doctor.sh) sum counts.
- [`test/test.sh`](../../test/test.sh) covers one-publication admission and cleanup, a missing first semaphore, late capacity refusal, weighted refresh with guarded release, a malformed version-one record, and duplicate names before store creation. [`test/wrapper-lifecycle.py`](../../test/wrapper-lifecycle.py) covers weighted publication boundaries and cleanup.
- At tag `v0.8.0`, `lib/160-with.sh` stored `--sem` in a single variable, so a repeated `--sem` replaced the earlier one, and `lib/055-record-validation.sh` accepted only `git-locks-slot/1`.
- The [README](../../README.md#quick-start) documents the syntax and the upgrade requirement. The [0.9.0 changelog entry](../../CHANGELOG.md) documents the upgrade requirement. [Usage](../usage.md) documents the syntax only.
