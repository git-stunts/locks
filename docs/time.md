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

## Renewal

`extend` requires the selected reservation to be live at the snapshot's clock:
`expires > now`. Equality is expired. An expired acquisition is refused with
`reason: expired`, exit 1, without changing the root. Acquire a new reservation
with `claim` after expiry; extending the old acquisition cannot revive it.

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
for the Rust preview, never shortens a lease. The Bash reference has no renewal
mode. The snapshot's liveness check is not atomic with wall time and publication; a
process can pause after planning. Git's root comparison detects competing data
changes, not the passage of time. It does not fence a command's filesystem writes.

## Waiting

`--wait 08` means eight seconds; `--wait 010` means ten. Zero allows one admission pass: after a lost root comparison it plans again at once, up to 200 publication attempts, and it never sleeps for a held resource. Each wait window uses the system wall clock, or with test hooks the `GIT_LOCKS_CLOCK` file, whose backward step is a `clock` error before the next attempt. A wrapper waits for all requested resources together. Invalid samples, failed clock reads, and a detected backward step while retrying return a `clock` error. The wrapper ends the wait when it observes the deadline after a refusal. A sleep or an in-flight retry can cross that deadline: after the one-second pause the Bash reference starts another pass without checking the deadline again. The wrapper publishes its paths and all requested semaphore claims together, so a failed wait leaves no partial reservations.

The [reservation lifecycle decision](decisions/reservation-lifecycle.md#admission) sets the admission bound for every implementation: after the first pass, no pause targets an instant later than the deadline, though a clock step can still carry the clock past it during the pause, and no pass or replan starts in a later second, and every Git call has a 10-second budget. The Bash reference does not meet that bound yet. A pass can start after the deadline when the clock passes it during the pause, a pass that starts before the deadline can replan past it, and no Git call has a time limit, so a stalled Git call can hold admission indefinitely; [#151](https://github.com/git-stunts/locks/issues/151) closes these gaps. The Bash wait stays on the wall clock, so a forward clock step ends it early. The Rust preview makes the same whole-second decisions on the same waiting clock, adds a monotonic backstop that ends a wait `N + 1` seconds after it started, and measures its other deadlines on monotonic elapsed time; leases stay on the wall clock.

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
