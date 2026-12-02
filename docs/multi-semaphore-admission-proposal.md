# Proposal for multiple semaphore claims in `git locks with`

**Status** Draft for the Rust preview.

Taskalisk produces an exclusive hold set and a count for each named meter in a dispatch batch. That set needs one admission decision before the task's command can run. The existing `with` command stores one semaphore name. Repeating the flag overwrites the preceding value, and a job can claim one slot in a named semaphore. [Current wrapper](../lib/160-with.sh) · [Taskalisk requirement](https://github.com/flyingrobots/taskalisk/issues/187)

## Command contract

Retain `--sem NAME` as one slot. The proposed Rust preview accepts a separate `--sem` for each distinct semaphore, with `NAME*COUNT` for an explicit number of slots. An integration supplies each claim as an argument. An example requests two compiler slots, one network slot, and an exclusive worktree hold.

```sh
git locks with --job task-42 --holder coordinator \
  --sem 'compiler*2' --sem network worktree/task-42 -- cargo test
```

Reject duplicate names, zero or unrepresentable counts, invalid names, and malformed claims before observing or changing the store. The current semaphore grammar remains the CLI boundary. Taskalisk needs a documented mapping for its broader meter-name grammar, including `/`, before it can generate the vector. That mapping must preserve identity and avoid collisions with existing semaphore names.

An acquisition succeeds only when the same transaction reserves all path keys and slot counts against one observed Git root. A capacity refusal leaves the invocation with no reservations and does not start the child. A transient root conflict is retried under the existing admission deadline. Expansion into a series of independent `with` calls can hold only part of the set and has different contention behavior. [State protocol](state-protocol.md) · [Time and deadlines](time.md)

## State and supervision

An acquisition identity covers the whole set. Verification immediately before launch checks ownership and liveness of every member. Cleanup releases only reservations still owned by that acquisition, with the existing guarded publication rules. Any planned renewal uses the same ownership predicate. [Acquisition identity](decisions/acquisition-identifiers.md) · [Wrapper lifetime](wrapper-lifetime.md)

The typed state needs to distinguish how many capacity units an acquisition owns. The proposed representation is one counted reservation per acquisition and semaphore. Before publishing that representation, determine the store version and reader rollout that prevent an older reader from counting it as a single unit. Keep the Bash reference available under its existing store and command contract while the preview is evaluated. [Rust roadmap](../ROADMAP.md)

## Verification

- Run an installed preview against an isolated store with two named semaphores, one count above one, and a path hold. Verify all requested reservations are simultaneously visible during the child process.
- Fill one semaphore or race a competing acquisition. Verify that the losing invocation never starts a child and leaves no reservation from its own partial candidate.
- Compare normal exit, child failure, and cancellation. Verify guarded cleanup of every owned member and preservation of unrelated claims.
- Exercise the single-claim invocation and rejected argument forms. Record the exact executable identity and command vector available to Taskalisk.

Delivery belongs with the Rust admission and supervision work. This draft defines the consumer requirement and first verification cases. [Rust supervision task](tasks/GL-045.md)
