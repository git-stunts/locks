# The Rust preview's terminal receipts (git-stunts/locks#266)

The native macOS evidence that the Rust preview's `with` owns the terminal as [the wrapper lifetime](../../wrapper-lifetime.md#the-rust-previews-supervisor) says. Observed on macOS: the command holds the terminal's foreground while it runs; Ctrl-Z then `fg`, and `&` then `fg` after the command stopped on a terminal read, keep that ownership; INT and TERM reach the command's group; a failed launch, whose launching child was seen leading the foreground group, gives the terminal back to a caller without job control; and a sandbox that forbids setuid binaries runs it without any `ps`. Not observed on macOS, and covered only by the Linux Docker suites (`tests/preview_with.rs`, the supervisor's unit tests and `test/wrapper-lifecycle.py`): `bg`, a cancelled launch, a failed launch gate, a refused handoff, the handover at a terminal stop after an early `fg`, and a Ctrl-Z between the handoff and `exec`. A Linux container cannot certify a macOS terminal.

The owner authorized this bounded probe class on 2026-12-04 (git-stunts/locks#139 and #146): a dedicated pseudo-terminal session the probe creates itself, never the operator's own terminals, no host-wide campaign.

## Executables

The candidate is a directory holding the preview built natively (`cargo build --locked --release --bin git-locks-preview`) from commit `2a21118`, this branch merged with `main` after its last change to the preview's source, and a router named `git-locks` (the one in [development](../../development.md#rust-preview-binary)) that sends `with` and the other ported commands to the preview and everything else to `bin/git-locks`. Each report's header records the SHA-256 of every file in that directory (preview `5ff80b89…f4dd8`, router `fa6cb5b4…165b1e`); `<candidate>` stands for its path, `<run>` for each attempt's temporary directory and `~` for the home directory.

- macOS 26.7.3 (25G342), arm64, kernel 25.6.0; the interactive caller is GNU Bash 5.3.20.

## Terminal probe

`python3 docs/studies/child-setpgid/probe.py --executable <candidate>/git-locks --layout preview --out docs/studies/rust-with-terminal/evidence --label native-preview --repeat 3` ([evidence/native-preview-report.json](evidence/native-preview-report.json)): the [child setpgid probe](../child-setpgid/README.md#native-probe-procedure) with the preview's process layout and one added condition, `failed launch`. Its command does not exist, so the launching child takes the terminal and its `exec` then fails. The wrapper runs under a `bash -c` inside the interactive shell; that `bash -c` has no job control, so only the wrapper can give it the terminal back, and it then checks from its own group whether it holds the terminal (`caller_owns_terminal_after`). A job-control shell would take the terminal back itself, so the interactive shell's own check (`shell_owns_terminal_after`) cannot show a restore. The test hooks' launch gate holds the launching child once it has taken the terminal, for a snapshot (`launching_child_held_terminal`: the foreground group is led by a child of the wrapper, outside the wrapper's group). The check fails when the restore is removed: a build whose failed launch skips it reported `caller_owns_terminal_after` false while `shell_owns_terminal_after` stayed true. 39 attempts, 3 per condition:

| Condition | Exit | Terminal | Command saw | Descendant | Released |
| --- | --- | --- | --- | --- | --- |
| foreground, interactive Bash | 17 | command's group while it ran; shell after | input | ended | yes |
| foreground through `git locks` | 17 | same | input | ended | yes |
| foreground, reservation released by the command | 125, `lost` with `command_status` 17 | same | input | ended | yes |
| Ctrl-C | 130 | same | SIGINT | ended | yes |
| Ctrl-C through `git locks` | 130 | same | SIGINT | ended | yes |
| TERM to the wrapper | 143 | same | SIGTERM | ended | yes |
| `&`, then `fg` | 17 | the shell while the command was stopped in the background; the command's after `fg` | input after `fg` | ended | yes |
| redirected stdin | 17 | command's group; shell after | file input | ended | yes |
| Ctrl-Z, then `fg` | 17 | the shell at both prompts while stopped; the command's after `fg`; shell after | input after `fg` | ended | yes |
| failed launch | 127 | the launching child's group in the gate; the caller's `bash -c` after | (none) | (none) | yes |
| no controlling terminal | 17 | none | piped input | ended | yes |
| job-control script | 17 | command's group | input | ended | yes |
| job-control script exporting `SHELLOPTS` | 17 | command's group | input | ended | yes |

No attempt printed job-control text or failed. The exported-`SHELLOPTS` row is the [#255](https://github.com/git-stunts/locks/issues/255) case: the preview starts no shell between itself and the command, so the command stays in the foreground. The failed-launch row also shows, on this kernel, that `tcgetpgrp` still names the launching child's group after that child is gone, which is what lets the wrapper recognise and reclaim it.

## Failed launch without a test gate

The ungated case runs the native Rust preview directly under a caller without job control. The command names a missing executable. Each attempt has its own pseudo-terminal and store. The caller checks its foreground ownership immediately after the wrapper exits, before the interactive shell regains control. The [unmodified candidate](evidence/native-ungated-failed-launch-report.json) returned 127, restored the caller's foreground group, and released its reservation in all three attempts. With [one restore call removed](evidence/native-mutant-failed-launch-report.json), the caller lacked the foreground in all three attempts. The interactive shell still held the foreground at its next prompt and the reservations still cleared in both builds. The ungated runs show the outcome visible to the caller. Only the earlier gated snapshot records who held the foreground during the launch.

Both candidates came from `46ebdadfdddd2a11af5421136eae822b8317f5fe` on macOS 26.7.3 arm64. For the negative control, the only source edit removed `report.restore(terminal)` from the spawn-error arm of `Group::spawn` in `unix.rs`. Each build used `cargo build --locked --release --bin git-locks-preview`. Copy each binary under the name `git-locks` into its own empty directory and run `python3 docs/studies/child-setpgid/probe.py --layout preview --executable <directory>/git-locks --repeat 3 --out <evidence-directory> --label <label> 'failed launch ungated'`. The generated headers identify the executable by SHA-256. After capture, we added the source commit, the change made for the negative control, and the SHA-256 of each build's `unix.rs` to the retained headers. A fresh probe run emits the executable hashes. We annotated the earlier gated and sandbox report headers with the candidate commit identified in their original study notes.

## Sandbox that forbids setuid binaries

`python3 docs/studies/rust-with-terminal/sandbox.py --executable <candidate>/git-locks --out docs/studies/rust-with-terminal/evidence` ([evidence/native-sandbox-report.json](evidence/native-sandbox-report.json)) runs `with --job probe-1 --holder probe --ttl 30 x/ -- python3 command.py` under `sandbox-exec` in a pseudo-terminal it creates. Every seatbelt profile forbids executing a setuid binary (`forbidden-exec-sugid`), the denial behind [#125](https://github.com/git-stunts/locks/issues/125); the profile allows everything else and reports every exec, and `log stream` records the reports as the exec trace. `log stream` can print its header before it delivers reports, so the trace opens only once the report of a sandboxed exec of a uniquely named copy of `true` has arrived, and closes on another; the report records that the trace holds the sandbox's first exec (the router) and the command's interpreter. A control run of `/bin/ps` under the same profile is refused (`Operation not permitted`, status 71) with one `forbidden-exec-sugid` denial.

Result: the command found itself in the terminal's foreground, read the typed line, and `with` exited with its status 7, with no `with-failed` line and the reservation released. The trace has 45 execs: the router and its `env`, `bash`, `readlink` and `dirname`; the preview; 35 runs of `git`; `mkdir`, `mktemp` and `mv`; and the command's Python. It has no `ps` and no setuid denial.

## Limits

- Pseudo-terminals stand in for a terminal emulator; the interactive caller is Bash, not zsh.
- Three attempts per condition bound a frequent race, not a rare one. Two launch windows are a few instructions wide and are not probed natively. If the caller’s shell regains the terminal between the launching child’s foreground check and its handoff, the child can take it back. The [isolated PTY witness](ownership-window.md) orders those operations on macOS and Linux. A Ctrl-Z producing that ordering in the preview remains unobserved. A Ctrl-Z after the handoff and before `exec` is dropped by the launching child (the Linux suite holds the child there and sends it).
- A caller without job control (`git locks with -- vim` from a `make` recipe or `ssh -t host cmd`) gets no job of its own for the wrapper: Ctrl-Z stops the command and the wrapper, the caller does not report a stop, and a second Ctrl-Z or a `kill -CONT` is needed. Not probed; registered for [#169](https://github.com/git-stunts/locks/issues/169).
- The exec trace comes from the sandbox's own reports, which cover processes inside the sandbox only, which is every process `with` starts. A dropped report would hide an exec; the separate setuid-denial count, zero in this run and one for the control, would still show a refused `ps`.
