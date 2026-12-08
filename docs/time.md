# Time and integer boundaries

All integer inputs use one decimal grammar: ASCII digits only, with leading
zeros allowed. Signs, expressions, whitespace, and values above
`9223372036854775807` are refused before arithmetic. Stored numeric fields use
the same parser. Output and newly written records use canonical decimal.

| Input | Minimum | Additional condition |
| --- | ---: | --- |
| TTL | 1 | `now + ttl` must fit the signed 64-bit range |
| Wait duration | 0 | `system clock + wait` must fit that range |
| Semaphore capacity | 1 | Fits that range |
| Test clock override | 0 | Fits that range; an explicitly empty value is invalid |
| Test clock file contents | 0 | Fits that range; one optional trailing newline; empty is invalid |

The program checks the remaining range before adding a duration. It never tries
an overflowing addition and then checks the wrapped result. The largest valid
TTL therefore depends on the clock: at epoch 8, the largest expiry is obtained
with TTL `9223372036854775799`.

Invalid arguments and `GIT_LOCKS_NOW` values return a structured `usage` error,
exit 2. An invalid override is rejected before resolving or creating a store.
An overflowing claim, renewal, batch, or slot acquisition publishes nothing;
`with` never starts its command for rejected time input. A failed batch may
leave unreferenced candidate blobs from earlier records, but never a partial
reservation.

## Lease time

Ordinary commands obtain Unix seconds from `date +%s`. The system clock must
produce a nonnegative integer in the same range. A failed command or malformed
sample produces a structured `clock` error, exit 2, instead of raw Bash output
or an invalid reservation record.

One sample is cached for a snapshot's decisions. Reading a new snapshot clears
the cached time: a writer that loses publication, or a waiter taking another
attempt, checks liveness and calculates expiry again. An expiry that would
overflow after a retry is refused even if it fitted during the first attempt.

`GIT_LOCKS_NOW` is a test override. It requires `GIT_LOCKS_TEST_HOOKS=1` and uses
the same decimal parser. It fixes lease time but does not change the wait clock.
Without that opt-in, any supplied override returns a `usage` error before store
access. Omit the override to use the system clock; an empty value is an error.
Use test mode only with an isolated test store. See [test controls](testing.md#test-controls).

`GIT_LOCKS_CLOCK=<file>` is the Bash reference's moving test clock. It also requires `GIT_LOCKS_TEST_HOOKS=1`, uses the same decimal parser on the file's contents, and cannot be combined with `GIT_LOCKS_NOW`. It replaces the system clock for both lease time and wait time: the `--wait` deadline and its one-second retry interval are measured on the file's value, so a test decides when time passes. See [tests do not use wall clocks](testing.md#tests-do-not-use-wall-clocks).

When `GIT_LOCKS_NOW` is unset, the Bash reference samples the lease clock
during argument checks for `claim`, `batch`, `extend`, and `sem acquire` before
it opens the store. `with` checks the wait clock first and then the lease clock,
also before it opens the store. The snapshot may sample lease time again for
its own decisions.

## Renewal

`extend` requires the selected reservation to be live at the snapshot's clock:
`expires > now`. Equality is expired. An expired acquisition is refused with
`reason: expired`, exit 1, without changing the root. Acquire a new reservation
with `claim` after expiry; an `extend` that reads the old acquisition expired
cannot revive it (for one paused after planning, see below).

Workers should retain the `acquisition` from their successful claim and pass it
to `extend --job <id> --ttl <seconds> --acquisition <id>`. A different current
identity is refused with `reason: superseded`, exit 1. Both liveness and identity
are rechecked after a failed root comparison. Successful renewal keeps that
identity even though its record OID changes, so the original receipt guards
subsequent renewals and release.

Without `--acquisition`, renewal deliberately addresses the current live job,
like an unguarded `release --job`. This is an administrative operation among
trusted callers; a holder name is descriptive, not authentication. Missing jobs
still produce `missing`, exit 1. An explicitly empty or multiline guard is a
usage error. The cooperating-worker example uses the guarded form.

A renewal sets expiry to `now + ttl`, which may shorten the previous deadline.
Manual renewal with `extend` stays the default and keeps this rule. The opt-in
supervised renewal of `with --renew`, defined by the
[reservation lifecycle decision](decisions/reservation-lifecycle.md#opt-in-renewal-with---renew)
for the Rust preview and implemented there
([#78](https://github.com/git-stunts/locks/issues/78), [wrapper lifetime](wrapper-lifetime.md#renewal-with---renew)),
never shortens a lease: each cycle sets every member's expiry to
`max(current, now + ttl)` on the lease clock, and schedules the cycles on
monotonic elapsed time, so a wall-clock step moves no deadline. Renewal and
stopping the command cannot fence a paused writer or retract effects outside
the store. The Bash reference has no renewal mode and refuses `--renew`. The snapshot's liveness check is not atomic with wall time and publication; a
process can pause after planning. Git's root comparison detects competing data
changes, not the passage of time. It does not fence a command's filesystem writes.

Supervised renewal checks that every member is still owned and live. A competing acquisition changes the root, so a late renewal must reread the store and cannot overwrite the winner. To handle expiry without a competing writer, the Rust preview bounds publication by the earlier of the wrapper's cycle deadline and the earliest expiry found in the observed records. It reserves up to one second for the resolution of the lease clock. The stored expiry matters because a manual `extend` can shorten the same acquisition.

The supervisor also rereads lease time at the publication gate to catch a forward wall-clock step after planning. A plan that misses either time check writes no root. The wrapper rereads the store solely to classify the refusal and reports `lost` for members it now finds expired, missing or superseded, or `with-failed` with reason `renewal` if they are still live. The Git subprocess receives the same deadline. A Git ref update and the supervisor's time check are separate operations. A timed-out ref update can have committed, and the supervisor treats success observed after the bound as a failed cycle and attempts guarded cleanup. The elapsed-time bound assumes the lease clock does not advance faster than monotonic time.

Manual `extend` checks liveness at its snapshot in both implementations. The tests pause a live manual extension, move the lease clock past expiry without writing the root, and show that the extension can still publish. See `test/renewal.py` and the Rust `commit` and `preview_with` tests for the deterministic schedules ([#305](https://github.com/git-stunts/locks/issues/305)).

## Waiting

`--wait 08` means eight seconds; `--wait 010` means ten. Zero allows one admission pass: after a lost root comparison it plans again at once, up to 200 publication attempts, and it never sleeps for a held resource. Each wait window uses the system wall clock, or with test hooks the `GIT_LOCKS_CLOCK` file, whose backward step is a `clock` error before the next attempt. A wrapper waits for all requested resources together. Invalid samples, failed clock reads, and a detected backward step while retrying return a `clock` error. With the clock at `start`, sampled once while the arguments are checked and before the store is read, the deadline is `D = start + N`; a deadline past the numeric range is a usage error that leaves the store untouched. The first pass always runs to its end. After a refused pass the wrapper samples the clock and ends the wait if it reads `D` or later; otherwise it pauses one second, samples again, and starts another pass only if that sample is not past `D`. In a pass after the first, a replan after a lost root comparison starts only if a clock sample taken before it is not past `D`. When the wait ends at the deadline, the wrapper prints the refusal it last observed and exits 1. The wrapper publishes its paths and all requested semaphore claims together, so a failed wait leaves no partial reservations.

The [reservation lifecycle decision](decisions/reservation-lifecycle.md#admission) sets the admission bound for every implementation: after the first pass, no pause targets an instant later than the deadline, though a clock step can still carry the clock past it during the pause, and no pass or replan starts in a later second, and every Git call has a 10-second budget. The Bash reference meets the pass and replan bound for `with` and `sem acquire` ([#151](https://github.com/git-stunts/locks/issues/151)), and gives each admission and cleanup publication (`git update-ref`) a 10-second budget: a call still running at the budget is terminated (TERM, then KILL after up to one second) and reported as a `store-write` error whose `detail` names the budget, with exit 2. Because that call may have committed, `with` never launches the command and runs cleanup guarded by its acquisition identity; `sem acquire` has no cleanup, so a slot it may have committed expires at its TTL or is released with `sem release --acquisition`. No pass or replan starts after second `D` once the first pass has ended, and the publication call of the attempt in progress ends within its budget. The other Git calls of an attempt are not yet bounded in the Bash reference: the snapshot read, building the successor tree (`read-tree`, `update-index`, `write-tree`) and hashing or writing objects (`hash-object`), so a stall in one of them still holds admission. The budget is counted as 1,000 polls 10 ms apart, so it lasts at least 10 seconds of real time (somewhat more under load) and a wall-clock step does not shorten it; under test hooks with `GIT_LOCKS_CLOCK` it is counted in whole seconds of that file. The Bash wait stays on the wall clock, so a forward clock step ends it early. The Rust preview's `sem acquire --wait` and its admission API ([#14](https://github.com/git-stunts/locks/issues/14)) make the same whole-second decisions on the same waiting clock in one wait loop, add a monotonic backstop that ends a wait with the refusal last observed `N + 1` seconds after it started, and give every Git call the backend makes to publish (writing record objects, building the successor tree and `update-ref`) a 10-second budget on monotonic elapsed time; the snapshot read and the planner's hashing of new record bytes (`hash-object --stdin`, without writing) are not yet bounded there either, except in a `with --renew` renewal cycle, where they have the same budget. Under test hooks with `GIT_LOCKS_CLOCK`, the preview's monotonic time is the sum of the clock file's forward moves, in whole seconds, since its first reading (a backward step adds nothing and stops nothing), so a test drives the budget and the backstop by rewriting the file. A busy ref lock is retried six times with five 20 ms pauses in both implementations; leases stay on the wall clock.

The Bash reference's waiting does not make lease time monotonic across processes, recheck the clock
atomically with a Git ref update, renew a running command, or fence filesystem
writes. Those are separate lifetime obligations. The clock can advance while
planning, Git is publishing, or the scheduler has paused a process.

## Regression evidence

`test/time-arithmetic.py` compares emitted values with Python's integer
arithmetic. It covers every TTL writer, safe and overflowing boundaries,
leading zeros, hostile numeric expressions, malformed system clocks, wait
deadlines, and wrapper cleanup after a clock failure. Controlled publication
races prove that both path and semaphore retries use fresh lease time and
recheck overflow. Every test runs through the hermetic Docker worker.

`test/renewal.py` checks the exact expiry boundary, stale acquisition guards,
identity-preserving renewal, and forced publication retries after expiry or
replacement. The sweep race uses a fresh replacement claim, since an expired
acquisition can no longer be renewed.
