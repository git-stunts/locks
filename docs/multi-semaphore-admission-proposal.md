# Proposal for multiple semaphore claims in `git locks with`

**Status** Implemented in the Git Locks 0.9.0 release candidate.

Taskalisk produces an exclusive hold set and a count for each named meter in a dispatch batch. That set needs one admission decision before the task's command can run. In Git Locks 0.8.0, repeating `--sem` overwrites the preceding value. That release lets a job claim one slot in a named semaphore. [Current wrapper](../lib/160-with.sh) · [Taskalisk requirement](https://github.com/flyingrobots/taskalisk/issues/187)

## Command contract

Retain `--sem NAME` as one slot. Git Locks 0.9.0 accepts a separate `--sem` for each distinct semaphore, with `NAME*COUNT` for up to 4,294,967,295 slots. An integration supplies each claim as an argument. An example requests two compiler slots, one network slot, and an exclusive worktree hold.

```sh
git locks with --job task-42 --holder coordinator \
  --sem 'compiler*2' --sem network worktree/task-42 -- cargo test
```

Reject duplicate names, zero or unrepresentable counts, invalid names, and malformed claims before observing or changing the store. The current semaphore grammar remains the CLI boundary. Taskalisk documents how its broader meter-name grammar maps to semaphore names, including the reserved prefix for encoded names. [Taskalisk projection](https://github.com/flyingrobots/taskalisk/pull/175)

An acquisition succeeds only when the same transaction reserves all path keys and slot counts against one observed Git root. A capacity refusal leaves the invocation with no reservations and does not start the child. A transient root conflict can trigger a fresh plan. The wrapper checks its wait deadline after a refusal, so a retry can start after the deadline if the preceding sleep crosses it. [Deadline tracking](https://github.com/git-stunts/locks/issues/151) Expansion into a series of independent `with` calls can hold only part of the set and has different contention behavior. [State protocol](state-protocol.md) · [Time and deadlines](time.md)

## State and supervision

An acquisition identity covers the whole set. Verification immediately before launch checks ownership and liveness of every member. Cleanup checks the acquisition before releasing each requested reservation. Releasing an owned parent path retains the existing cascade to its descendants. Any planned renewal uses the same ownership predicate. [Acquisition identity](decisions/acquisition-identifiers.md) · [Wrapper lifetime](wrapper-lifetime.md)

A weighted reservation uses one `git-locks-slot/2` record per job and
semaphore. Its `count` field records the number of capacity units. Readers
treat the existing `git-locks-slot/1` records as one unit. A reader that
supports only the older format refuses a store containing weighted records.
Upgrade the clients that share the store before producing weighted records.

## Verification

- Run the installed CLI against an isolated store with two named semaphores, one count above one, and a path hold. Verify all requested reservations are simultaneously visible during the child process.
- Fill one semaphore or race a competing acquisition. Verify that the losing invocation never starts a child and leaves no reservation from its own partial candidate.
- Compare normal exit, child failure, and cancellation. Verify guarded cleanup of every owned member and preservation of unrelated claims.
- Exercise the single-claim invocation and rejected argument forms. Record the exact executable identity and command vector available to Taskalisk.

The same admission and cleanup contract applies to the Rust port. [Rust supervision task](tasks/GL-045.md)
