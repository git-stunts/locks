# Wrapper lifetime

`with` is a synchronous command launcher. Its reservation authority is Git;
there is no daemon, external mutex, heartbeat service, or filesystem fence.

## Admission and cleanup

The wrapper generates one acquisition identity and plans every requested path and semaphore claim against one state root. They publish together. Waiting holds no partial reservation, and one `--wait` deadline covers the whole admission, as the [reservation lifecycle decision](decisions/reservation-lifecycle.md#admission) sets it ([#151](https://github.com/git-stunts/locks/issues/151)): the first pass runs to its end, and after it no pass or replan starts in a second later than the deadline (see [Waiting](time.md#waiting)). Each Git call in an admission attempt and each cleanup publication has a 10-second budget. A publication terminated at its budget may have committed, so the wrapper reports a `store-write` error, never launches the command, and runs cleanup guarded by its acquisition identity: cleanup releases this invocation's members if they are present, changes nothing otherwise, and never removes another publisher's `refs/locks/state.lock`. The exit stays 2 unless cleanup itself fails, which adds `with-failed` with reason `cleanup` and exit 125. A live job or slot with the same name is refused with `reason: active`; a second wrapper cannot take over the first wrapper's running command.

After publication, the wrapper reads another snapshot and checks that every
requested acquisition remains present, matches its identity, and is live. A
failed check prevents command launch. Once the command ends, cleanup reads the
state again and conditionally publishes all still-owned releases together.
Root contention causes both ownership checks and release planning to run again.
A replacement acquisition is preserved, including one published during cleanup.
Renewal and family updates may change record OIDs without changing ownership.

The wrapper reports `lost` for each missing, superseded, or expired acquisition.
An expired acquisition still owned by the wrapper is removed during cleanup.
`command_status` records the wrapped command's exit status, or null when it did
not launch. An operational failure to verify ownership, launch the command, or release ownership produces the
underlying error and a `with-failed` line. Failed cleanup cannot become success.

| Situation | Exit |
| --- | ---: |
| Admission refused, including an active job | 1 |
| Invalid input or operational admission failure | 2 |
| Ownership lost or verification/cleanup failed | 125 |
| INT or TERM received | 130 or 143 |
| Healthy lifecycle | Wrapped command's status |

Cancellation keeps its signal status even if cleanup also fails; the failure is
reported on stderr. A wrapped command can itself return 125; the `lost` or
`with-failed` diagnostic distinguishes a wrapper failure. Lifecycle JSON uses
stderr; the command retains its own stdin, stdout, and stderr.

## Cancellation

TERM sent to the Bash wrapper during admission reaches the pass itself. Any in-flight Git publication finishes or reaches its budget before cleanup checks the wrapper's acquisition ID. A lost root comparison cannot start another publication attempt, the command never starts, and the wrapper exits 143 ([#228](https://github.com/git-stunts/locks/issues/228)).

Bash job control puts the command in a separate process group. A short-lived Bash supervisor preserves terminal input, foreground/background ownership, and Ctrl-Z/resume behavior. The system `ps` utility supplies the caller's process and terminal group IDs (the `pgid` and `tpgid` fields on Linux and macOS). When the caller is in the terminal's foreground group, the supervisor hands the terminal to the command; otherwise it resumes the command in the background and waits for it. If `ps` exits with status 126 or 127, which the shell reports when it cannot execute `ps` (as on macOS inside a sandbox that forbids setuid binaries, or where `ps` is not installed), the supervisor takes the background path. INT and TERM are forwarded, and command status and cleanup behave as usual, but the command never owns the terminal's foreground and Ctrl-Z/resume does not work. Ctrl-Z stops the wrapper and the command; `fg` resumes the wrapper but leaves the command stopped while the wrapper keeps its reservations, until Ctrl-C ends the wrapper with status 130. A command that reads the terminal gets no input and stops, which stops the wrapper with its reservations held, and it stops again on every `fg` or resume. A stopped wrapper acts on TERM only after it is continued: end it with Bash's `kill %1`, or send TERM and then CONT; it then ends with status 143 and releases its reservations. Any other nonzero status from `ps`, or groups the supervisor cannot parse, prevents command execution. Only the status is checked, so a `ps` wrapper script that itself exits 126 or 127 also takes the background path. A private start gate delays execution until the wrapper knows the command group's PID. Failure to establish this launch boundary prevents command execution.

While a stopped wrapper waits to be resumed, its supervisor waits with Bash job control off, so nothing it runs in that wait takes the terminal from the caller's shell ([#139](https://github.com/git-stunts/locks/issues/139)). Before that fix each `sleep` of that wait ran as a job-control foreground job: it took the terminal, and on its exit Bash handed the terminal to the stopped wrapper's group; the caller's interactive Bash then read end-of-file at its prompt and exited (macOS and Linux), hanging up the stopped wrapper.

The supervisor and the command's own shell are Bash processes, and Bash can print job-control text from them: a diagnostic such as `git-locks-supervisor: child setpgid (PID to PGID): Operation not permitted`, a notice such as `git-locks-supervisor: line 35: 54375 Hangup: 1 sleep 0.01` (Debian's Bash 5.2 starts the same notice with `environment:`), or a job notice such as `[1]+  Stopped ...`. These lines appear on the wrapper's stderr, or on the terminal for a notice printed while the supervisor foregrounds the command; they are outside the JSON lifecycle stream and follow no fixed prefix, so a consumer that parses stderr as JSON lines must skip every line that is not JSON. On Linux, Ctrl-Z still prints Bash's multi-line `[1]+  Stopped  BASH_ENV=/dev/null ...` notice for the stopped command shell on the terminal; macOS Bash 5.3 did not print it in the study. The `child setpgid` line was reported once from native runs on 2026-10-05; it was not reproduced in the conditions the [child setpgid study](studies/child-setpgid/README.md) records (macOS and Linux, foreground, `&` then `fg`, redirected stdin, no controlling terminal, Ctrl-Z then `fg`, job-control scripts), and the study's trace of the supervisor finds no step whose `setpgid` can fail with `EPERM` while the supervisor runs. In every recorded attempt terminal ownership, INT and TERM delivery, descendant termination, `command_status` and reservation release were as this page states, apart from the Ctrl-Z defect above and the exported-`SHELLOPTS` condition below, both now fixed.

For command lookup failures, the Bash wrapper prints `git-locks: <command>: <reason>` to stderr between `claimed` and `released`. A missing name, path, or dangling chain gets `command not found` and status 127. The lookup follows symlinks and applies the filesystem limits to the whole path. A symlink loop gets `Too many levels of symbolic links`, an overlong component gets `File name too long`, a directory gets `Is a directory`, an unsearchable directory or non-executable file gets `Permission denied`, and a path through a file gets `Not a directory`. Both implementations return 126 for a directory, a denied executable or a path through a file. The Rust preview returns 127 for a missing interpreter. The Bash symlink-loop and overlong-component cases exit 126. A readable script with a missing `#!` interpreter gets `No such file or directory` and the same 126 or 127 the launcher’s Bash would return. [#210](https://github.com/git-stunts/locks/issues/210) · [#306](https://github.com/git-stunts/locks/issues/306)

The wrapper checks the file system immediately before launch. Bash can still report a path that disappears between the check and execution as not found. To confirm the missing-interpreter status, the wrapper tries a private executable probe in its scratch directory and can retry in `/tmp` when a custom `TMPDIR` prohibits execution. If neither location can run the probe, Bash supplies the status and diagnostic. A command that starts owns its stderr.

A caller that exports `SHELLOPTS` with `monitor` set, such as a script that runs `set -m; export SHELLOPTS`, gets the same terminal handoff ([#255](https://github.com/git-stunts/locks/issues/255)). Every Bash process the wrapper starts inherits an exported `SHELLOPTS`, and the supervisor turns job control on, so the command's own Bash shell starts with it on as well; that shell turns job control off before it runs anything, so the command runs in the group the supervisor foregrounds. Before this fix the command shell ran the command in a background group of its own: a command that read the terminal stopped, received TERM, and the wrapper exited 149. The command still inherits an exported `SHELLOPTS`, now without `monitor`. The command shell restores the caller's `nounset` and `pipefail` settings just before it runs the command, while the wrapper and supervisor use their own settings for setup and teardown ([#259](https://github.com/git-stunts/locks/issues/259)).

INT and TERM received by the wrapper are forwarded to the command group. After
a two-second grace period, the wrapper sends KILL to that group and waits for
its supervisor before cleaning up reservations. Remaining ordinary descendants
are also stopped when the command finishes; background work must not outlive
its wrapped command. A small exit receipt preserves command status even when
Bash's foreground-job handling aborts on an interrupt. These Bash processes
exist only for the invocation, with no persistent service or external authority.

If a signal arrives during a Git admission publication, cleanup waits for that
operation to finish so it can release the acquisition it may have published.
A signal sent to the whole caller group can destroy the publication receipt;
cleanup still checks the identity allocated before admission.
A pending signal prevents command launch even when publication succeeded before
the parent received the receipt. Filesystem delays can delay Git operations.
SIGKILL cannot be trapped. Commands that detach into other process groups are
outside this cancellation mechanism and must manage their own lifetime.

## The Rust preview's supervisor

The Rust preview (`git-locks-preview`, not installed) runs `with` under the same admission, cleanup and exit rules without any helper process ([#265](https://github.com/git-stunts/locks/issues/265)). It installs its INT and TERM handlers before admission, launches the command only after reverification finds every member owned and no INT or TERM pending at the launch decision, and starts it directly in a new process group of its own (`setpgid` at spawn, through Rust's `Command::process_group`). It never runs `ps`: it reads its own process group with `getpgrp` and the terminal's foreground group with `tcgetpgrp`, so a `ps` that fails, is missing or is refused by a sandbox that forbids setuid binaries changes nothing. One event loop forwards each INT and TERM to the command's group. When the command ends, or a signal has arrived, the loop tells the group to stop, INT after an INT and TERM otherwise, then sends CONT so a stopped member acts on it; when no member remains it cleans up, and after a two-second grace it sends KILL to the group first. So background work started by the command does not outlive it, as with the Bash wrapper. A group member the wrapper may not signal does not end supervision early. When the command's leader stops (by `SIGSTOP`, for example) while no stop has been asked for, the wrapper stops itself too, and when its caller continues it, it continues the command's group, so a caller's job control sees one job. The command's status is its exit code, or 128 plus the signal that ended it. A command that cannot be found gets 127, and one that exists but cannot be executed gets 126, each with a one-line diagnostic on stderr, as from a shell. A bare command name is resolved to the first file on `PATH` that the invoking user can execute. An empty entry or `.` selects the working directory. An unset `PATH` uses the system utility search path. A file the kernel will not execute as a program (`ENOEXEC`, a script without `#!`) runs under `/bin/sh` from the path that search found. A launch that fails for lack of resources (`EAGAIN`, `ENOMEM`) is `with-failed` `launch`, exit 125. The wrapper unblocks the signals it handles for itself, so a caller that blocked `SIGCHLD` does not leave it waiting; the command starts with an empty signal mask and with the default disposition of every signal the wrapper handles. A signal its caller ignored stays ignored, in the wrapper and in the command, as across any `exec`: a caller that ignores INT has a wrapper that INT does not stop.

The preview owns the terminal as the Bash wrapper does ([#266](https://github.com/git-stunts/locks/issues/266)). Its terminal is the controlling terminal, found on stdin, stdout or stderr, or opened as `/dev/tty` (for reading only) when all three are redirected. The command gets the terminal's foreground before it executes: the launching child, already leading its own group, checks that the terminal's foreground group is still the wrapper's and then makes its own group the foreground (`tcsetpgrp`, with `SIGTTOU` blocked), all between `fork` and `exec`, so a command that reads the terminal at once gets its input and never stops on `SIGTTIN`. The child does this itself because Rust's `Command::spawn()` returns only after the child's `exec` attempt: a gate that waited for the parent would deadlock, so nothing in it waits for the wrapper. A wrapper in the background of its terminal hands nothing over, and its command runs in its own background group. INT or TERM that reaches the wrapper before the child checks the cancellation pipe for the last time cancels the launch. The command never runs and the wrapper exits with the signal's status. A signal after that check can arrive before `exec`. The command may start, and the supervisor forwards the signal to the command group. When the launch fails (a command that cannot be found or executed, a cancelled launch, or a failed handoff), the wrapper gives the terminal back to its own group before it prints anything. When the command ends, the terminal goes back to the wrapper's group before the command's remaining group is told to stop and before cleanup prints its lines; it does so whenever the command's group still holds the terminal, and never takes the terminal from a group it did not hand it to. Ctrl-Z stops the command's group; the wrapper gives the terminal back to its own group and stops itself with its reservations held, so the caller's shell reports the job stopped and takes the terminal. On `fg` the wrapper hands the terminal to the command again and continues its group; on `bg` it continues the group without the terminal, and a command that then reads the terminal stops again, which stops the wrapper. A wrapper started with `&` whose command stops on a terminal read stops too; on `fg` it hands the command the terminal and continues it, and if it was brought to the foreground before the command touched the terminal, the command's first terminal stop hands it over at once without stopping the wrapper. A caller that exports `SHELLOPTS` with `monitor` changes nothing, as the preview starts no shell of its own between the wrapper and the command. A Ctrl-Z that reaches the launching child after it took the terminal and before `exec` is dropped, so it cannot leave the wrapper waiting on a stopped launch. On macOS, in a pseudo-terminal session ([the preview's terminal receipts](studies/rust-with-terminal/README.md)), the foreground handoff, Ctrl-Z then `fg`, `&` then `fg`, INT, TERM and the restore after a failed launch were observed, as was a run inside a sandbox that forbids setuid binaries whose exec trace contains no `ps`; `bg`, a cancelled launch and the other launch failures are covered by the Linux suites only.

A failed launch handoff emits the `with-failed` event with reason `launch` and a null `command_status`. The command does not run, and the wrapper releases the reservations it still owns before exiting 125.

Like the Bash wrapper, this supervisor is not a resource fence, with or without a terminal. Without `--renew` it reports a lost reservation when the command ends; it does not stop a command whose reservation expired or was released, and it cannot retract what the command wrote. Commands that leave its process group, or start a new session, are outside its cancellation.

TSTP sent to the preview wrapper while its command is running requests a job stop. The supervisor sends SIGSTOP to the entire command group before stopping the wrapper, with reservations held. This also applies when the command's leader stops by itself and the wrapper must suspend. On resume, the wrapper continues the group. If launch succeeds, a TSTP received during launch is handled when supervision starts. INT and TERM use the separate launch cancellation path. The guarded Linux tests cover direct wrapper TSTP and the order of these actions on Linux ([#276](https://github.com/git-stunts/locks/issues/276)). Evidence for other operating systems comes from their own runs.

Starting `with ... &` gives the caller a job it can resume with `fg` or `bg` when the calling shell uses job control. A wrapped command that reads `/dev/tty` while its group is in the background stops on `SIGTTIN`. With a successful handoff on `fg`, the preview continues it in the foreground and the read can proceed. If the handoff stays unavailable, as in the Bash fallback when `ps` cannot execute, each `fg` can stop the command again because its group still lacks the foreground.

### Renewal: `with --renew`

`git-locks-preview with --renew ...` renews every member of the invocation while the command runs ([#78](https://github.com/git-stunts/locks/issues/78)), as the [reservation lifecycle decision](decisions/reservation-lifecycle.md#opt-in-renewal-with---renew) defines it: the path reservation (its job record and the path entries naming it) and every semaphore slot, weighted or not, but not a `--parent` job. The flag takes no value and needs `--ttl` of at least 3; a smaller TTL is a `usage` error naming `--ttl`, exit 2, before the store is selected. The Bash reference refuses `--renew` as an unknown option ([contract register](contract.md#deliberate-differences-from-the-bash-reference), D7).

The supervisor's one event loop runs the renewal; no thread or helper process does, so no renewal starts after the wrapper exits, including after `kill -9` of the wrapper; a `git update-ref` already running at that moment may still complete, and it can only extend this invocation's own members of the root it replaces. A cycle falls due `floor(TTL / 3)` seconds of monotonic time after the instant the last successful cycle sampled its lease time (the admission counts as the first), and must publish within `TTL - 1` seconds of that instant. It reads one root, requires every member to carry this invocation's acquisition and be live, and publishes one guarded update that moves every member's expiry to `max(current, now + TTL)`, keeping its acquisition, holder, `claimed` value and slot count; a lease is never shortened, and a cycle with nothing to extend publishes nothing. A successful cycle prints nothing. A cycle runs only while the command runs and no INT or TERM has arrived; when the command exits during a cycle, the cycle finishes, and cleanup then releases what it renewed.

When a cycle finds a member missing, superseded or expired, or fails operationally (a Git call fails or exceeds its 10-second budget, 200 root comparisons are lost, the lease clock fails, or the cycle deadline passes), renewal stops. Every Git call of a cycle has the budget on monotonic time, the snapshot read and hashing included, so a stalled call holds the supervisor's loop, and with it signal forwarding and stop-on-loss, for at most 10 seconds; a killed read is a `store-read` error naming the budget. When renewal stops, the wrapper stops the command's group: TERM, a two-second grace, then KILL. Cleanup runs as without the flag, guarded by the acquisition, and the wrapper prints the `released` lines, then one `lost` line per lost member with the command's status after it was stopped (143 after TERM), or, after an operational failure, the failure's line when it happened (the `store-read`, `store-write` or `clock` error, or `refused` with reason `transaction` after 200 lost comparisons; a passed cycle deadline prints none) and `with-failed` with reason `renewal` after the `released` lines. A failed cleanup adds its own `with-failed`. The exit is 125, unless INT or TERM to the wrapper keeps 130 or 143. Without `--renew`, `with` behaves exactly as before.

The schedule runs on the process's monotonic clock, so a step of the wall clock does not move it. A backward step makes `now + TTL` earlier than the stored expiry, so cycles publish nothing until the clock catches up; a forward step past the expiry makes the next cycle a loss with reason `expired`. Under the test hooks with `GIT_LOCKS_CLOCK`, the preview's monotonic time counts only the clock file's forward moves, so a backward step stops nothing, and when the test makes `<clock>.ready` a FIFO the wrapper writes there the clock reading at which its next cycle falls due, once after each cycle and once after it reads a stepped clock. INT or TERM can end the wait for a FIFO reader, for both admission and renewal. The guarded Rust tests hold an adjacent `<clock>.ready.waiting` FIFO to observe the first attempt that finds no reader.

A wrapper that is itself stopped (SIGSTOP, or because its command stopped) renews nothing while stopped; when it continues past a lease's expiry, the next cycle reports the loss. Renewal and stopping cannot fence a paused writer or retract effects outside the store: a command that writes between its lease's expiry and its TERM overlaps the next owner ([TTL remains a cooperative obligation](#ttl-remains-a-cooperative-obligation)).

On a terminal, renewal's stop works as it does without one: native macOS evidence shows a foreground command stopped after an administrative release, with `lost` (reason `missing`, status 143), exit 125 and the terminal back with its caller ([renewal terminal receipt](studies/rust-with-renew/README.md)).

## TTL remains a cooperative obligation

The [reservation lifecycle decision](decisions/reservation-lifecycle.md) keeps
this the default. Without `--renew` there is no automatic renewal or termination
at TTL expiry, and the Bash reference has no `--renew`: it refuses the option as
unknown, with exit 2. The Rust preview implements `with --renew`
([#78](https://github.com/git-stunts/locks/issues/78), [above](#renewal-with---renew)): it renews every
acquisition of the invocation in one publication and stops the command when one
is lost. Even then, stopping and renewal cannot fence a paused writer or retract
effects outside the store. A command that keeps
writing after expiry may overlap a later owner; reporting that loss cannot undo
its writes. Keep work that holds semaphore slots within its TTL. The
`extend --acquisition` operation renews path reservations. Clock changes,
scheduling pauses, and the gap between verifying
ownership and executing code cannot be made atomic with a Git ref publication.
External writes require a resource that can enforce fencing if that guarantee is
needed. An administrative release or replacement can also revoke ownership while
the command runs. `check` is an observation, never launch authorization.

## Evidence

The guarded Docker suite checks path and semaphore loss, exact expiry, combined
admission, active-job refusal, four forced stale-admission races, a replacement
during cleanup, expiry/replacement before launch, cancellation after publication
but before its receipt, forwarding to child processes, forced termination of a
stubborn group, cleanup and launch failures, background terminal ownership, terminal restoration,
Ctrl-Z/resume, group cancellation across publication, and stdin/status preservation. The
cooperating-worker example verifies the updated supersession exit and leaves
its replacement acquisition intact.
