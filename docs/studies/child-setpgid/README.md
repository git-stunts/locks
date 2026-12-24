# `child setpgid` study (git-stunts/locks#139)

Native coordination runs on 2026-10-05 printed `git-locks-supervisor: child setpgid: Operation not permitted` once. This study asks where that line can come from, whether it changes terminal ownership, signal delivery, child lifetime, exit status or reservation cleanup for `git locks with`, and records every attempt to reproduce it.

## Outcome

- The warning was not reproduced. 132 native macOS attempts (60 against the `ad762cf` build and 60 against this branch, both with the supervisor, and 12 against the installed executable; all ran to completion or to a recorded failure, the installed executable's `terminate` attempt failing with `StopIteration`) and 72 Linux Docker attempts covered the six conditions the issue lists, plus INT, TERM, `git locks` through Git and a lost reservation; none printed `child setpgid`.
- Diagnosis: not reproduced, so no `EPERM` can be attributed to one process, group and moment. In its place, as #139's amended acceptance allows, the [Static trace](#static-trace) covers every `setpgid` call that prints the warning (the child branch of Bash's `make_child`, in each fork the supervisor makes) with the `EPERM` conditions of `setpgid` (a session-leader target, a target in another session, or a target group with no member in the caller's session), and the process-group snapshots in the four reports for executables with the supervisor show none of them occurring. No process below the supervisor is a session leader (the `s` in `stat` marks only the caller's shell or, without a terminal, the wrapper itself). The command shell always leads a group of its own PID. On Linux every command shell, command and descendant has the supervisor's `sess`; macOS `ps` prints `sess` as 0, so there the shared session rests on the trace: every one of these processes is a fork of the supervisor that never calls `setsid`. The trace finds no step of the supervisor whose `setpgid` can fail with `EPERM` while the supervisor runs. The recorded line also lacks the `(PID to PGID)` text every Bash version studied prints with it, so it was not captured verbatim.
- The probe found a different, harmful defect in the same function, on both platforms: after Ctrl-Z, the supervisor's wait for resumption ran each `sleep` as a job-control foreground job, which took the terminal and then left it with the stopped wrapper's process group. The caller's interactive Bash read end-of-file at its next prompt and exited in 5 of 5 native macOS attempts and 2 of 3 Linux Docker attempts, hanging up the stopped wrapper; on macOS its reservation was still held when the shell had exited. This PR fixes it (the supervisor waits with job control off) and pins it with the regression `child setpgid warning: ctrl-z and fg keep the shell terminal` in `test/wrapper-lifecycle.py`.
- One open, harmful condition: a caller that exports `SHELLOPTS` with `monitor` set runs the command in a background group of its own; a command that reads the terminal stops, receives TERM, and the wrapper exits 149 (both platforms, before and after the fix). It is not repaired here; it is [#255](https://github.com/git-stunts/locks/issues/255), which blocks #146, the successor of #14. The study's other follow-ups are [#256](https://github.com/git-stunts/locks/issues/256).

## Executables and platforms

| Label | Executable | `git locks version` | SHA-256 of the script | Source |
| --- | --- | --- | --- | --- |
| installed | `~/.local/bin/git-locks` (file dated 2026-09-16) | 0.7.0 | `fc686ce320cdebba1420f2bb6e7d56f2cd79c1e40ecdd7b31178a9d2cf27aae3` | predates the supervisor: the string `git-locks-supervisor` does not occur in it, so it cannot print the line |
| ad762cf | `bin/git-locks` rebuilt by `scripts/build.sh` from `git archive ad762cf` | 0.7.0 | `4ce15f402e72b27f49f71bc0b4b025ea4ece7991fd890974287e7fc2660c7b44` | identical to the committed `bin/git-locks` at `ad762cf9d7f6b7b43c970a80aa28c1a05da797d4`; its supervisor is unchanged since `3f912c5` (2026-10-04), the build current when the warning was seen |
| head | `bin/git-locks` at `d62e3b8` (this PR's fix) | 0.9.0 | `984447a2c1b503f5bc3fd7f205528544737b55767dd0633c4e1af455daef0a49` | this branch |

- macOS: 26.7.3 (25G342), arm64, kernel 25.6.0, GNU Bash 5.3.20 from Homebrew as `/usr/bin/env bash` (the wrapper's interpreter, so also the supervisor's `${BASH}`). The interactive caller in the probe is that Bash.
- Linux: the guarded Docker worker (OrbStack kernel 7.2.12, aarch64, Debian GNU Bash 5.2.15).

A Linux result is not a macOS result. Each table below names its platform.

## Static trace

Bash prints `child setpgid` from one place, the child branch of `make_child` (`jobs.c`, Bash 3.2.57 line 1747, 5.2.37 line 2250, 5.3 line 2391), after `fork` and only with job control on: `setpgid(mypid, pipeline_pgrp)`, reported as `child setpgid (%ld to %ld)` with the shell's error name (`$0`) as prefix. The prefix `git-locks-supervisor` is the supervisor's `$0`, so the line comes from the supervisor or from one of its forks before that fork execs.

With job control on (`set -m`, `lib/160-with.sh` line 283), the supervisor forks four kinds of child (line numbers at `d62e3b8`):

| Fork | `pipeline_pgrp` in the child | Can the child's `setpgid` fail with `EPERM`? |
| --- | --- | --- |
| the command shell, `... &` (lines 286-298) | 0, so the child's own PID | no: a fresh child is never a session leader, and a process may always lead a new group of its own PID |
| `$(ps -o pgid= -o tpgid= ...)` (line 316) | `shell_pgrp` (`subst.c` `command_substitute`) | only if that group has no member in the child's session; `shell_pgrp` is `getpgid(0)` taken at `set -m` (`set_job_control`), the supervisor's own group, and the child itself is a member of it when it calls `setpgid` |
| `sleep 0.01` and `rm` while a stopped wrapper waits (lines 348-349) | 0 before the fix; job control is off there after it | no, for the same reason as the command shell |
| none other: `fg`, `bg`, `jobs`, `kill`, `wait`, `read`, `printf` are builtins | | |

`EPERM` from `setpgid(pid, pgid)` needs a session leader as target, a target in another session, or a `pgid` other than the target's PID that names no group with a member in the caller's session. That is POSIX, and it is what XNU implements: `setpgid` in `bsd/kern/kern_prot.c` (apple-oss-distributions/xnu `main` at `f6217f891ac0`) returns `EPERM` only for those cases, and its `pgrp_find` misses a group only when the group has no members (`pg_ref_try` refuses `PGRP_REF_EMPTY`); `enterpgrp` never returns `EPERM`. A Bash that inherited `SHELLOPTS` with `monitor` starts with job control forced on, moves itself into a group of its own and back when it has no terminal (`initialize_job_control`), and still ends with `shell_pgrp` equal to its group, so it does not change the table.

So, while the supervisor is alive, none of its forks can produce the warning. A process trace cannot attribute an `EPERM` that never occurred; the snapshots in the evidence files record `pid`, `ppid`, `pgid`, `tpgid`, `sess` and `stat` for the descendant, command, command shell, supervisor, wrapper and caller at each handoff instead. `dtruss` and `ktrace` were not used: both need System Integrity Protection relaxed on this host, which is outside the authorized probe.

## Attempts

Each attempt ran in a pseudo-terminal session the probe created (`pty.fork`), or for the no-terminal condition in a new session without a controlling terminal, with its own temporary repository and store, removed afterwards. Every wait was an event: a marker read from the terminal, a FIFO open, or process exit. "Released" means `git locks list` printed nothing afterwards; "descendant" is a `sleep 300` the command started.

macOS, ad762cf (5 attempts each, [evidence/native-ad762cf-report.json](evidence/native-ad762cf-report.json)):

| Condition | Warning | Exit | `command_status` | Terminal | Command saw | Descendant | Released |
| --- | --- | --- | --- | --- | --- | --- | --- |
| foreground, interactive Bash | 0/5 | 17 | - | command's group while it ran; shell after | input | ended | yes |
| foreground through `git locks` | 0/5 | 17 | - | same | input | ended | yes |
| foreground, reservation released by the command | 0/5 | 125 | `lost` with 17 | same | input | ended | yes |
| Ctrl-C | 0/5 | 130 | - | same | SIGINT | ended | yes |
| Ctrl-C through `git locks` | 0/5 | 130 | - | same | SIGINT | ended | yes |
| TERM to the wrapper | 0/5 | 143 | - | same | SIGTERM | ended | yes |
| `&`, then `fg` | 0/5 | 17 | - | the caller's shell while the command ran in the background; the command's after `fg` | input after `fg` | ended | yes |
| redirected stdin | 0/5 | 17 | - | command's group; shell after | file input | ended | yes |
| Ctrl-Z, then `fg` | 0/5 | shell exited | - | **wrapper's group while the shell showed its prompt** | SIGTERM | ended | **no, at the shell's exit** |
| no controlling terminal (`setsid`, pipes) | 0/5 | 17 | - | none | piped input | ended | yes |
| job-control script (`bash -c 'set -m; ...'`) | 0/5 | 17 | - | command's group | input | ended | yes |
| job-control script exporting `SHELLOPTS` | 0/5 | **149** | - | command shell's group, not the command's | **no input; SIGTERM** | ended | yes |

macOS, head (5 attempts each, [evidence/native-head-report.json](evidence/native-head-report.json)): every row as above except Ctrl-Z, then `fg`, which now exits 17 with the command reading its input after `fg`, the shell owning the terminal at its prompt and afterwards, the descendant ended and the reservation released. The `SHELLOPTS` row is unchanged.

macOS, installed (1 attempt each, [evidence/native-installed-report.json](evidence/native-installed-report.json)): no warning in the 11 attempts that ran. This executable has no supervisor; its descendant `sleep` survived the wrapper in 8 of the 11 attempts that ran, which later releases fixed. The `terminate` attempt did not run (recorded as `StopIteration`), because this executable's process tree does not have the shape the probe uses to find the wrapper.

Linux Docker, ad762cf and head (3 attempts each, [evidence/docker-ad762cf-report.json](evidence/docker-ad762cf-report.json), [evidence/docker-head-report.json](evidence/docker-head-report.json)): no warning in 72 attempts, and every row matches the macOS rows above, with two differences. On ad762cf, Ctrl-Z, then `fg` lost the caller's shell in 2 of 3 attempts (at its prompt the terminal's foreground group was 0, and Bash printed `environment: line 35: 4490 Hangup sleep 0.01`, a different prefix from macOS for the same notice); the wrapper then released its reservation. The third attempt completed with exit 17. On head all 3 completed with exit 17. On Linux, Ctrl-Z also printed Bash's notice for the stopped command shell, `[1]+  Stopped  BASH_ENV=/dev/null "${BASH}" ...` with the command shell's whole script, on the terminal, in every attempt on both ad762cf and head; the fix does not remove it. macOS Bash 5.3 printed no such notice in any attempt.

### The Ctrl-Z defect

Native process trace, ad762cf, attempt 0 (`ps` snapshots in the evidence file):

1. Command ready: the terminal's foreground group is the command's group (54247); the supervisor (54240) is in the wrapper's group (54035); the caller's Bash is 54033.
2. Ctrl-Z stops the command's group. The supervisor's `fg` returns and Bash gives the terminal to the supervisor's `shell_pgrp`, the wrapper's group. The supervisor sends TSTP to the wrapper, which stops itself; the caller's Bash reports `[1]+ Stopped` and takes the terminal.
3. The supervisor then waits for the wrapper to be resumed, running `sleep 0.01` in a loop. With job control on, each `sleep` leads a group of its own and calls `tcsetpgrp` for it (`make_child`, with `SIGTTOU` blocked, so the call succeeds from the background), and when it exits the supervisor's `wait_for` gives the terminal back to `shell_pgrp`, the stopped wrapper's group.
4. When the caller's Bash shows its prompt, the terminal's foreground group is 54035, the wrapper's. The caller's next read fails, Bash treats it as end-of-file, warns `There are stopped jobs.`, and exits on the second read. Its exit hangs up its jobs; the supervisor prints `git-locks-supervisor: line 35: 54375 Hangup: 1 sleep 0.01`, a Bash job notice on stderr outside the JSON stream.

On Linux the same steps occur: during development the regression observed the supervisor's first wait-loop `sleep` leading its own group in 6 of 6 Docker runs (3 against this branch before the fix, 3 against ad762cf), holding the terminal in 2 of them; those runs were not retained as files. Whether the caller's shell loses the terminal depends on when its read meets one of those handoffs (5 of 5 native attempts, 2 of 3 Docker attempts), so the regression checks the mechanism (the wait-loop child is not a job-control job and does not own the terminal) as well as the effect (the shell owns the terminal at its prompt, `fg` resumes the command on the terminal, exit 17, descendant ended, reservation released).

The fix turns job control off for that wait and back on before the supervisor foregrounds the command again. `set -m` then recomputes `shell_pgrp` as the same group, so the later `fg` behaves as before.

## The six properties

| Property | Affected? | Evidence |
| --- | --- | --- |
| Terminal ownership | affected by Ctrl-Z before the fix; unaffected otherwise | Ctrl-Z rows and the trace above; every other row: command's group while it runs, the caller's shell at its prompt afterwards (`shell_owns_terminal_after`) |
| INT and TERM delivery | unaffected | Ctrl-C rows: the command's handler recorded SIGINT and the wrapper exited 130; TERM row: SIGTERM recorded, exit 143 |
| Ctrl-Z, then `fg` | affected before the fix (macOS: caller shell exits); unaffected after | Ctrl-Z rows, ad762cf against head; regression in `test/wrapper-lifecycle.py` (Linux) |
| Survival of ordinary descendants | unaffected | the descendant `sleep 300` had ended (gone or a zombie) after every wrapper exit on ad762cf and head |
| `command_status` | unaffected | the lost-reservation row: `lost` carries `command_status` 17 and the wrapper exits 125; healthy rows exit with the command's 17 |
| Reservation release | affected by Ctrl-Z before the fix (held when the caller's shell exited); unaffected otherwise | `Released` column |

## Limits

- The reports were written by earlier revisions of `probe.py`; later revisions only add hang guards (a failed attempt when the shell prompts before the command starts, and a gate that cannot block on a dead command), and `git_locks_on_path` in the header. A later revision adds, for the Rust preview's terminal receipts ([#266](https://github.com/git-stunts/locks/issues/266), [study](../rust-with-terminal/README.md)), `--layout preview` (the command's parent is the wrapper, and the header records the hash of every file beside the executable) and a `failed launch` condition, whose wrapper runs under a `bash -c` without job control inside the interactive shell, so only the wrapper can give that caller its terminal back; under `--layout preview` the test hooks' launch gate holds the launching child for a snapshot of it owning the terminal before its `exec` fails. The preview study also records an explicitly requested `failed launch ungated` condition for its native restoration check. The default condition list still produces the original study run.
- Pseudo-terminals stand in for a terminal emulator; Terminal.app and iTerm were not used, by the authorization's terms. The interactive caller was Bash 5.3, not zsh, the macOS login shell.
- Ctrl-Z through `git locks` was not attempted: Git does not report a stopped child to its caller, so the shell never shows `Stopped`, and the probe has no event to wait on.
- Five attempts per condition bound a frequent race, not a rare one.
- `/bin/bash` 3.2 cannot run `git-locks` (it needs Bash 4.1 or later), so it was not probed; its `make_child` prints the same message.

## Native probe procedure

The owner authorized this probe on 2026-12-04 (issue comment) for a dedicated pseudo-terminal session the probe creates, against the installed executable and a build of `ad762cf`. To repeat it:

1. Export and build `ad762cf` away from any checkout in use: `git archive ad762cf | tar -x -C /tmp/gl139-ad762cf`, then `bash scripts/build.sh` there; record `shasum -a 256 bin/git-locks` and compare it with `git show ad762cf:bin/git-locks | shasum -a 256`.
2. Run, from this repository, without Docker: `python3 docs/studies/child-setpgid/probe.py --executable /tmp/gl139-ad762cf/bin/git-locks --out docs/studies/child-setpgid/evidence --label native-ad762cf --repeat 5`, then the same with `--executable ~/.local/bin/git-locks --label native-installed`, and with a copy of this branch's `bin/git-locks` named `git-locks` (so `git locks` finds it) and `--label native-head`.
3. The probe opens its own pseudo-terminal with `pty.fork`, starts `bash --norc --noprofile --noediting -i` there (or a `set -m` script, or a new session without a terminal), types the wrapper command, and records for each attempt: the executable's path, SHA-256 and `git locks version`; macOS and Bash versions; the condition; the full transcript (for the first attempt of each condition and for every attempt with a warning or a failure); `ps -o pid,ppid,pgid,tpgid,sess,stat,args` for the command's descendant, command, command shell, supervisor, wrapper and caller with `tcgetpgrp` at each handoff; the exit status; every JSON lifecycle line and its `command_status`; signals the command received; whether the descendant survived; whether `git locks list` is empty; and every line matching `child setpgid` or other Bash job-control text. It writes `<label>-report.json`, with the home directory, run directory and repository replaced by `~`, `<run>` and `<repo>`. In the committed reports, run-directory prefixes left by an earlier revision that shortened `args` before replacing paths, including those cut short partway through the macOS per-user temporary directory's name, were also replaced by `<run>` (`test/child-setpgid-evidence.py` checks that none remain), and the scratch build directories by `<ad762cf-build>` and `<head-build>`.
4. It touches no other terminal and kills only its own session and the process groups its snapshots recorded.

The Linux run is `python3 scripts/docker-run.py python3 docs/studies/child-setpgid/probe.py --executable <candidate> --label docker-<name> --repeat 3`, with the report under `.test-results/artifacts/child-setpgid/`.
