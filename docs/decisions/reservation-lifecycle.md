---
schema: "git-locks-decision/1"
id: "reservation-lifecycle"
status: "accepted"
task: "GL-033"
issue: "https://github.com/git-stunts/locks/issues/138"
created: "2026-12-04"
decided: "on merge"
decided_by: "James Ross"
baseline_commit: "60f73240d5f5bd46b995c658e88323fd696b2e52"
---

# Reservation lifecycle

## Status

James Ross decides this record, because it fixes public guarantees: the default lifecycle of `git locks with`, an opt-in renewal mode, admission deadlines, and the clocks they use. Only he merges decision records, so the merge that adds this file is the acceptance, and by his ruling the merge date is the decision date. The front matter uses the same `decided` and `decided_by` keys as [acquisition-identifiers](acquisition-identifiers.md) and [weighted-semaphore-admission](weighted-semaphore-admission.md); `issue` (#138) is both the task issue and the decision issue.

Accepting this record changes no runtime behavior. It is the contract that three implementation issues build against: [#151](https://github.com/git-stunts/locks/issues/151) makes the Bash reference honor the admission deadline, [#14](https://github.com/git-stunts/locks/issues/14) implements admission with deadlines in the Rust preview, and [#78](https://github.com/git-stunts/locks/issues/78) implements opt-in renewal in the Rust preview's wrapper. Where the Bash reference on `main` already behaves as this record requires, the record says so and cites the code and the test; where it does not, the record names the issue that closes the gap.

## Decision

Of the options in #138:

- **A, chosen.** Manual renewal stays the default. Nothing about a `with` invocation without the new flag changes. An opt-in supervised mode, `with --renew`, renews every acquisition of the invocation and stops the command when it loses one.
- **B, not chosen.** Supervised renewal by default would change the behavior of every long-running wrapped command and needs a versioned breaking change. No user requirement asks for it.
- **C, not chosen.** Documenting the obligation only would close #78 as not planned and leave a long command no way to learn of its loss before it ends.
- **D1, chosen with one rule for the first pass.** One admission deadline bounds every replan, sleep and Git call after the admission's first pass, and every Git call has a finite budget. `--wait 0` keeps its current meaning: one pass, which may replan after a lost root comparison but never sleeps for a held resource (see [Admission](#admission)).
- **D2, not chosen.** Count-bounded replans with no time limit on a Git call leave `--wait N` unbounded under a stalled Git call.
- **E, adopted as a limit.** Stopping a process and renewing a lease cannot fence a stale writer. Enforcement needs a resource adapter ([#85](https://github.com/git-stunts/locks/issues/85)); this record claims no fencing ([Limits](#limits)).

The record introduces no breaking change under the [version and upgrade policy](../contract.md#version-and-upgrade-policy). `--renew` is a new optional flag, and the one new `reason` value it brings is emitted only under that flag. The admission deadline turns an unbounded wait into a refusal or error line that the same invocation can already print.

## Default mode

Without `--renew`, `with` behaves as the Bash reference does on `main`, which [wrapper lifetime](../wrapper-lifetime.md) describes:

- It verifies ownership after admission and before launch ([`with_verify`](../../lib/160-with.sh)). A member that is missing, superseded or expired prevents the launch: `lost` with `command_status: null`, exit 125.
- It neither renews nor stops the command at expiry. A command that outlives its TTL can overlap a later owner; the wrapper reports that loss only at cleanup.
- Cleanup releases every still-owned member in one publication guarded by the acquisition identity ([`with_cleanup`](../../lib/160-with.sh)). It also removes a member that expired but still carries this acquisition. It preserves a replacement. It prints `released` lines, then one `lost` line per lost member. It exits 125 only when cleanup reports a loss or fails; when every member was still owned and live and is released, the wrapper exits with the command's own status, unless the wrapper received INT or TERM or the launch failed, so a command that exits 0 returns 0.
- `extend` remains the manual renewal for path reservations. It sets expiry to `now + ttl`, which may shorten the lease, and refuses an expired lease with `reason: expired`. With `--acquisition` it also refuses a replaced lease with `reason: superseded`; without it, it renews whatever live job has that name ([time](../time.md#renewal), [`cmd_extend`](../../lib/140-extend.sh)). `sem acquire` on a live slot of the same job refreshes it the same way, without an acquisition guard. Neither changes.

Evidence: `test/wrapper-lifecycle.py` cases `path lost expired`, `sem lost superseded`, `both expired`, `lost preserves command failure` and `publication boundary superseded`; `test/renewal.py` cases `expired guarded` and `live acquisition guard`.

## Opt-in renewal: `with --renew`

### Selection and scope

`git locks with --renew ...` selects guarded renewal for that invocation. The flag takes no value. It applies to every member the invocation admits: its path reservation (the job record and the path entries that point to it) and each of its semaphore slots, weighted or not. It does not renew a parent job named by `--parent`, and it does not apply to `claim`, `batch` or `sem acquire`, which start no supervised command.

`--renew` requires a TTL of at least 3 seconds. A smaller `--ttl` with `--renew` is a usage error, exit 2, before store discovery.

The mode is implemented in the Rust preview's wrapper by #78, on the supervisor of [#146](https://github.com/git-stunts/locks/issues/146). The Bash reference does not implement it: #78 rules out a second Bash supervision project. In the Bash reference `--renew` stays an unknown option, a usage error with exit 2, so a script that asks for renewal from a Bash client fails before it starts an unrenewed command. #78 adds the flag to the [input contract](../contract.md) and that difference to its register of deliberate differences.

### Schedule and margin

The wrapper measures renewal on monotonic elapsed time from one reference instant: the monotonic reading taken when the last successful cycle sampled its lease time, that is, when it read the snapshot whose `now` set the expiry. The admission counts as the first successful cycle. A successful cycle is one that published, or found nothing to extend ([below](#one-publication)). Taking the reference at the lease-time sample, not at the end of the publication, keeps the schedule ahead of the stored expiry: `expires` is the sampled whole second plus the TTL, so the lease is live for at least `TTL - 1` seconds after the reference instant, however long the publication took, while the lease clock does not step forward faster than monotonic time. The margins and the cycle deadline below carry the same qualification. A forward step of the lease clock can make a member already expired when the next cycle reads it; renewal then reports that member as a loss, `lost` with reason `expired`, and the wrapper stops the command and exits 125.

Let `I = floor(TTL / 3)` seconds. A renewal cycle starts when `I` seconds have elapsed since the reference instant. The expiry margin at which renewal starts is therefore at least `TTL - I - 1` seconds, which leaves at least one further interval for the cycle to finish before the lease could lapse.

A renewal cycle has its own deadline: `TTL - 1` seconds of monotonic elapsed time after the reference instant, which is no later than the lease's expiry. A cycle that has not published by then has failed operationally. When the wrapper resumes after a pause with the cycle deadline already passed, it publishes nothing, but it still reads one snapshot to classify the failure: a member that is missing, superseded or expired is reported as a loss, which takes precedence; otherwise the cycle is an operational failure.

### One publication

A renewal cycle reads one snapshot and plans one transition that renews every member of the invocation, then publishes it with the root comparison every write uses. It never renews one member without the others. After a lost root comparison it reads a fresh snapshot and plans again, up to the same 200 publication attempts every writer has, within the cycle deadline.

For each member, the cycle requires the current record to carry this invocation's acquisition and to be live at the snapshot's lease time (`expires > now`). It writes a new record with the same acquisition, the same holder and job, the same `claimed` value, and the same slot `count`. The record object IDs change; the acquisition does not ([acquisition identifiers](acquisition-identifiers.md)).

The new expiry of each member is `max(current expiry, now + TTL)`. A renewal never shortens a lease. That differs from `extend`, which sets `now + ttl` exactly, and the difference is deliberate: a supervised renewal must not move an expiry earlier when the lease clock steps backwards or when an operator has extended the lease by hand. When every member's current expiry is already at least `now + TTL`, the cycle publishes nothing and counts as successful.

A successful renewal prints nothing. The lifecycle lines of a successful invocation are the same with and without `--renew`.

### Outcomes of a renewal cycle

| Cycle result | Outcome |
| --- | --- |
| Published, or nothing to extend | Renewal continues; no line. |
| A member is missing, carries another acquisition, or has expired | Loss. Nothing is published, not even for the other members. The wrapper stops the command; the `lost` line names the reason: `missing`, `superseded` or `expired`. An expired member that still carries this acquisition is not revived. |
| A Git call fails, exceeds its budget, or the cycle deadline passes, including 200 lost root comparisons | Operational failure. The wrapper stops the command and reports `with-failed` with reason `renewal`. |

### Loss response: stop and report

On a loss or an operational renewal failure the wrapper:

1. Stops renewal. No renewal publication starts after this point, and the wrapper waits for one in flight to finish within its Git budget.
2. Sends TERM to the command's process group.
3. Waits a grace period of 2 seconds, the same grace that cancellation uses today ([`with_stop_child`](../../lib/160-with.sh)), measured on monotonic elapsed time.
4. Sends KILL to the process group if it has not exited, and waits for the group's supervisor.
5. Runs cleanup as in the default mode: one publication, guarded by the acquisition identity, that releases every member still carrying this acquisition, expired or not, and preserves a replacement.
6. Prints the `released` lines for what it released, then the reports: one `lost` line per lost member, or one `with-failed` line with reason `renewal`. A failed cleanup adds `with-failed` with reason `cleanup`. `command_status` is the command's exit status after it was stopped, for example 143 after TERM or 137 after KILL.
7. Exits 125.

INT or TERM sent to the wrapper keeps precedence, as today: the wrapper exits 130 or 143, even when it was already stopping the command for a loss, and a cleanup failure is still reported on stderr.

Commands that detach into another process group or session, with `setsid` or a double fork, are outside this mechanism, as they are outside cancellation today ([wrapper lifetime](../wrapper-lifetime.md#cancellation)). The wrapper does not find, renew for, or stop them, and they must manage their own lifetime.

### Output contract additions

`with-failed` gains the reason value `renewal`, which only an invocation with `--renew` emits. `lost` lines keep their shape. #78 adds the value to [`schema/git-locks.schema.json`](../../schema/git-locks.schema.json), with fixtures in `test/output-contract.py`. No event is added for a successful renewal.

## Clocks

**Lease time is wall-clock time in every implementation.** `claimed` and `expires` in stored records are Unix seconds, and a record is live when `expires > now` on the reader's wall clock, sampled once per snapshot ([time](../time.md#lease-time)). Bash and Rust clients that share one store must agree on liveness, so neither may substitute another clock for lease time. Wall clocks on one machine are shared, but they can step forwards or backwards, and the record's lease semantics inherit that.

**Rust measures every deadline on monotonic elapsed time**: the per-call Git budget, the renewal schedule and cycle deadline, the termination grace, and a backstop on the admission wait. A wall-clock step does not move any of them. The decisions inside a wait (when to pause, when to stop) follow the waiting clock described below, so that both implementations reach the same outcome. Rust tests drive these deadlines with a test-controlled monotonic clock, enabled only by the test-hook opt-in, never with real elapsed time; #14 and #78 define that hook.

**The Bash reference measures waiting on the wall clock.** Its `--wait` deadline and one-second retry interval use `date +%s`, or the Bash test clock, the `GIT_LOCKS_CLOCK` file under test hooks ([`system_now_v`, `clock_pause`](../../lib/030-time-refs-records.sh)). Bash has no monotonic clock without a new external command, and #151 adds none. A forward step therefore ends a Bash wait early. A backward step observed between attempts is a `clock` error, exit 2, before the next attempt, and nothing from that wait is published (`test/time-arithmetic.py` case `wall clock reversal fails explicitly`). The Bash per-call Git budget is a relative interval, not a comparison against the wall clock.

**One waiting clock for both implementations.** The waiting clock is the wall clock in whole Unix seconds (under test hooks, each implementation's test clock). Both implementations sample it at the same points: at the start of admission, after each refused pass, at the end of each pause, and before each replan in a pass after the first. A pause itself is a relative wait with no sample inside it, as Bash's `sleep 1` is on the system clock; only a test clock is polled while pausing, because that is how a test lets time pass, and a backward step seen by that poll is the same `clock` error. A sample earlier than the previous sample is a `clock` error, exit 2, before the next pass; a sample equal to or later than the previous one is not an error. The [admission rules](#admission) compare only these whole-second samples with the deadline. The [Bash reference exception for backward steps between replans](../contract.md#backward-clock-samples-between-admission-replans) applies during the cutover. Rust adds one backstop that Bash cannot have: a wait also ends, with the refusal it last observed and exit 1, when `N + 1` seconds of monotonic time have elapsed since admission started. The backstop only matters when the wall clock stalls or steps backwards by too little to be detected; that schedule is a deliberate difference, which #153 excludes from parity.

## Admission

These rules apply to `with` and to `sem acquire`, with or without `--wait`.

**Deadline.** At the start of admission the implementation samples its waiting clock and sets the deadline `D = start + N`, where `N` is `--wait` (default 0). A deadline past the integer range is a usage error, as today.

**Passes.** A pass reads a snapshot, plans every requested member, and publishes them together. When the publication loses the root comparison, the pass reads a fresh snapshot and plans again at once, without the one-second interval: a lost comparison means another writer published, not that a requested resource is held. A pass makes at most 200 publication attempts. It ends in success, a refusal (a held path, a full semaphore, an `active` job, a missing semaphore, or 200 lost comparisons as `reason: transaction`), an error, or a signal.

**The first pass always runs to its end.** The deadline does not cut it short. After it, the deadline bounds everything, compared in whole seconds of the waiting clock:

1. After each refused pass, sample the waiting clock as `s`. If `s >= D`, admission ends.
2. Otherwise pause for one second (on a test clock, until it reads `s + 1`); the target `s + 1` is never later than `D` because `s < D`.
3. Sample at the end of the pause as `t`. If `t > D`, admission ends without another pass. Otherwise start the next pass. A pass may therefore start in the second `D` itself, but never in a later second.
4. Within a pass after the first, every publication attempt runs to its end: its snapshot read and its publication. A replan after a lost root comparison starts only if a waiting-clock sample taken before it is not past `D`; otherwise admission ends.

When admission ends at the deadline, it prints the refusal it last observed and exits 1. With `--wait 1` and the clock at 100 at the start, `D` is 101: the first pass runs at 100, the pause ends at 101, and one more pass runs at 101, as on `main` today.

**`--wait 0`** therefore permits exactly one pass: up to 200 publication attempts, each after a lost root comparison, and no sleep for a held resource. That is the current Bash behavior, which `test/wrapper-lifecycle.py` relies on: in `stale admission race path`, `sem`, `both` and `weighted`, two wrappers with the default wait race, the loser's first publication loses the root comparison, and its replan refuses with `reason: active`, not `transaction`. Refusing after one publication would change that outcome for every default `with` that races an unrelated writer.

**Per-call budget.** Every Git invocation on the admission, verification, renewal and cleanup paths has a budget of 10 seconds. A call that exceeds it is terminated and reported as the error line of the operation that failed, `store-read` for a read and `store-write` for a publication, with a `detail` that names the timeout. The exit status is that of the path the call was on, as for any other operational failure there: during admission, exit 2 (see uncertain publication below); during verification, `with-failed` with reason `verification` and exit 125; during renewal, `with-failed` with reason `renewal` and exit 125; during cleanup, `with-failed` with reason `cleanup` and exit 125; 130 or 143 after a signal in every case. A ref lock held by another publisher is still retried six times with five 20 ms pauses and never removed ([store errors](../store-errors.md)).

**Bound.** No pass or replan after the first pass starts later than the second `D`, so admission returns no later than the end of its first pass or the end of second `D` (the instant `D + 1`), whichever is later, plus one publication attempt: a snapshot read and a publication, each within its Git budget. In Rust the monotonic backstop also ends the wait `N + 1` seconds after admission started, or at the end of the first pass if that is later, plus that one attempt. The first pass is itself finite: at most 200 attempts of a bounded number of Git calls, each within its budget.

**Uncertain publication.** When a publication call is terminated at its budget, or a signal arrives while it runs, its outcome is unknown: Git may have committed the new root. The wrapper then treats admission as possibly published. It does not launch the command, and it runs cleanup guarded by the acquisition identity it allocated before admission, which releases this invocation's members if they are present and changes nothing otherwise. It never removes `refs/locks/state.lock`. The exit is 2 for a budget timeout, or 130 or 143 for a signal. If cleanup itself fails, for example because the terminated call left the ref lock behind, the wrapper also prints `with-failed` with reason `cleanup` and exits 125, or keeps 130 or 143 after a signal. `sem acquire` has no cleanup step; a timed-out `sem acquire` exits 2, and its slot, if committed, expires at its TTL or is released with `sem release --acquisition`. The Bash reference includes the attempted acquisition ID in the timeout detail. Use that ID with the semaphore and job name to release only that acquisition. The Bash reference already handles a signal this way ([`cmd_with`](../../lib/160-with.sh) sets `W_ADMITTED` on a signal; `test/wrapper-lifecycle.py` cases `publication boundary cancel` and `publication boundary group-cancel`).

**Cancellation.** INT or TERM during admission ends it. A Git call in progress finishes or reaches its budget, no new attempt or sleep starts, cleanup runs as for an uncertain publication, the command never launches, and the wrapper exits 130 or 143 (`test/test-clock.py` cases `INT ends a with waiting on the test clock with 130 and nothing published` and `TERM ends a sem acquire --wait waiting on the test clock with nothing published`).

**Cleanup deadline.** Cleanup is not bounded by `D`, because it runs after admission, after the command, or after a cancellation. Its bound, the cleanup budget, is a count, not a duration: at most 200 publication attempts, each Git call within its 10-second budget. Cleanup never sleeps for a held resource, and a signal received during cleanup does not interrupt it. When cleanup cannot publish, the wrapper prints `with-failed` with reason `cleanup` and exits 125, or 130 or 143 after a signal; a failed cleanup never becomes success (`test/wrapper-lifecycle.py` case `cleanup fails`).

**Current Bash conformance.** The Bash reference checks the deadline after each refused pass, waits one second between passes, reports a backward clock step, preserves the first pass for `--wait 0`, and has a separate cleanup attempt count and handling for signals during publication ([`with_wait`, `with_acquire_once`, `sem_acquire_with_wait`](../../lib/160-with.sh), [`sem_acquire_once`](../../lib/170-semaphores.sh)). #151 added a clock sample after each pause and a deadline check before each replan after the first pass. It narrowed the Git time-limit gap by giving admission and cleanup `git update-ref` calls a 10-second budget. #227 then bounded the remaining admission calls for snapshot reads, path hashing, record writes, and successor-tree construction. #229 lets a budgeted publication wake when Git closes its completion pipe.

Before #151, Bash could start a pass after `D` when the clock crossed it during the pause and could replan after `D` in a later pass. The `test/test-clock.py` case `with --wait 10 refuses on its deadline once the clock passes T+10` now ends after the first snapshot at T. Before #151 it took a second snapshot at T+11. The `08`, `010`, and long leading-zero wait cases in `test/time-arithmetic.py` start the logical clock at 100 and wait for a signal on `clock.ready`. They advance the clock to one second before the deadline, observe the next wait request through the FIFO, then advance to the deadline. Each case checks that the wrapper exits with status 1 and reports refusal, the refs retain their original values, and the command never runs.

## Limits

Neither stopping a process nor renewing a lease fences a writer. A process can pause after its last ownership check, in the scheduler, on a page fault or under a debugger, and resume after its lease expired and another owner was admitted. Whatever it writes between resuming and being stopped overlaps the new owner. Renewal narrows that window to failures of the renewal itself, and stop-and-report turns a silent overlap into a reported one; neither closes it. Neither can retract an effect outside the store that already happened, such as a file written, a message sent, or a remote call made. A guarantee that a stale writer cannot mutate a resource needs that resource to enforce it, through a resource adapter such as the one #85 evaluates and the [fencing proposal](../fencing-proposal.md) describes. Acquisition identifiers and record object IDs are not fencing tokens.

## Schedules

Each row gives one outcome that the Bash reference and the Rust preview test against. Rows marked `--renew` apply only to the Rust preview. Unless a row says otherwise: job `w`, holder `alice`, TTL 30, path `x.md`, semaphore `gpu` with capacity 1, and the command is `sleep 600` (which exits 143 on TERM) or `true`.

| Schedule | Events on stderr, in order | Exit | Final store state |
| --- | --- | ---: | --- |
| Paused owner, default mode: `with --job w ... x.md -- true`; the command is held past the wrapper's verification; meanwhile `claim --job w --holder bob x.md` replaces the job; the command then exits 0 | `claimed`; `lost` reason `superseded`, `command_status: 0` | 125 | bob's job `w` holds `x.md`; nothing of alice's acquisition remains. Bash today: `test/wrapper-lifecycle.py` case `path lost superseded`. |
| Paused owner, `--renew`: `with --renew --job w ... x.md -- sleep 600`; the whole wrapper is stopped (SIGSTOP) for 60 seconds; meanwhile `claim --job w --holder bob x.md`; the wrapper is continued | `claimed`; `lost` reason `superseded`, `command_status: 143` | 125 | bob's job `w` holds `x.md`. Writes the command made after it was continued and before TERM are not fenced ([Limits](#limits)). |
| Renewed slot, `--renew`: `with --renew --sem gpu --job w -- <command that runs 100 seconds and exits 0>` | `acquired`; `released` for `gpu` | 0 | No slot of `w`. While the command ran, every renewal kept the slot's acquisition and moved its expiry to at least `now + 30` in one publication; `sem show gpu` never showed the slot free. |
| Replaced slot, default mode: `with --sem gpu --job w -- true`; during the command, `sem release gpu --job w` then `sem acquire gpu --job w --holder bob` | `acquired`; `lost` reason `superseded`, `semaphore: "gpu"`, `command_status: 0` | 125 | bob's slot is the only live slot of `gpu`. Bash today: `test/wrapper-lifecycle.py` case `sem lost superseded`. |
| Replaced slot, `--renew`: as above with `--renew` and `sleep 600` | `acquired`; `lost` reason `superseded`, `semaphore: "gpu"`, `command_status: 143`; the command receives TERM within one renewal interval (`I` = 10 seconds) plus one Git budget after the replacement, and KILL 2 seconds later if it has not exited | 125 | bob's slot is the only live slot of `gpu`. |
| Stalled publication: `with --job w x.md -- true`; the wrapper's own `git update-ref` blocks before it takes the ref lock and never returns | `error` reason `store-write`, `detail` naming the timeout, after 10 seconds | 2 | Unchanged: cleanup reads the root, finds no member of the acquisition, and publishes nothing. The command never launched. Bash: #151. |
| Forward lease-clock step, default mode: `with --job w --sem gpu x.md -- <command>`; while the command runs, the wall clock steps 3600 seconds forwards; the command exits 0 | `acquired` for `gpu`, `claimed` for the path; `released` for the path and for `gpu`; `lost` reason `expired` for the path and for `gpu`, `command_status: 0` | 125 | Nothing of `w`. Bash today: `test/wrapper-lifecycle.py` case `both expired`. |
| Backward lease-clock step while waiting: `x.md` held by another job; `with --wait 10 --job w x.md -- true`; the wall clock reads 100 at the start of admission and 99 after the first refusal | `error` reason `clock` | 2 | Unchanged; the command never launched. Bash today: `test/time-arithmetic.py` case `wall clock reversal fails explicitly`. |
| Backward lease-clock step, `--renew`: `with --renew --job w x.md -- <command>`; the wall clock steps 3600 seconds backwards while the command runs; the command exits 0 | `claimed`; `released` | 0 | Nothing of `w`. Every renewal after the step kept the later expiry; no lease was shortened, and renewal scheduling did not change. |
| Signal during admission: `with --job w --sem gpu x.md -- true`; after the admission publication commits, TERM is sent to the wrapper's whole process group, which ends the Git call and its receipt before the wrapper reads them | `released` for the path and for `gpu`; no `acquired` and no `lost` | 143 | Nothing of `w`. The command never launched. Bash today: `test/wrapper-lifecycle.py` case `publication boundary group-cancel`. |

## Consequences for other work

- #151 and #227: implement the Bash [Admission](#admission) deadline and Git budgets for `with` and `sem acquire`. #151 covers the deadline after the first pass, admission and cleanup publication budgets, and uncertain-publication cleanup. #227 covers the remaining admission Git calls. #533 covers snapshot reads during pre-launch verification and post-command cleanup. See [Waiting](../time.md#waiting) and [Wrapper lifetime](../wrapper-lifetime.md) for the Bash behavior.
- #14: implement the same admission rules in the Rust preview: whole-second decisions on the waiting clock at the same sample points, the backward-step `clock` error, the `N + 1` second monotonic backstop, and the Git budget on monotonic elapsed time.
- #78: implement [`with --renew`](#opt-in-renewal-with---renew) in the Rust preview, add `renewal` to the `with-failed` reasons in the schema, and add `--renew` to the input contract with a register row for the Bash reference.
- #153: test every row of [Schedules](#schedules) against both implementations.
- [#7](https://github.com/git-stunts/locks/issues/7) and [#77](https://github.com/git-stunts/locks/issues/77): may build on this record; it defines no notification or wait service.
- #85: owns any fencing guarantee.

## Evidence

The source baseline is the commit in the front matter.

- [`lib/160-with.sh`](../../lib/160-with.sh): `with_wait` checks the deadline only after `with_acquire_once` returns; `with_acquire_once` replans up to `RETRIES` times with a 10 ms pause; `with_verify` and `with_cleanup` classify `missing`, `superseded` and `expired` and guard release by acquisition; `with_signal` and `cmd_with` treat admission as possibly published after a signal; `with_stop_child` forwards the signal, waits up to 2 seconds, and sends KILL to the group.
- [`lib/000-prelude.sh`](../../lib/000-prelude.sh): `RETRIES=200`; the usage text says `with` does not renew or fence writes at expiry.
- [`lib/140-extend.sh`](../../lib/140-extend.sh): `extend` refuses an expired lease, refuses a superseded one only when `--acquisition` is given, and sets `now + ttl`.
- [`lib/170-semaphores.sh`](../../lib/170-semaphores.sh): `sem_acquire_once` replans up to `RETRIES` times; `plan_sem_acquire` refreshes a live slot with its acquisition and count.
- [`lib/060-the-transition-plan.sh`](../../lib/060-the-transition-plan.sh): `transact` runs `git update-ref` with no time limit and retries a held ref lock six times.
- [`lib/030-time-refs-records.sh`](../../lib/030-time-refs-records.sh): the wait clock, the backward-step error and the per-snapshot lease time.
- Tests on `main`: `test/wrapper-lifecycle.py`, `test/renewal.py`, `test/time-arithmetic.py` and `test/test-clock.py`, cases named in the sections above.
- Design background: [fencing proposal](../fencing-proposal.md), [design options](../design-options.md), roadmap card [GL-033](../tasks/GL-033.md).
