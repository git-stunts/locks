# The Rust preview's renewal stop-on-loss on a terminal (git-stunts/locks#78)

This is the native macOS evidence that `with --renew` stops a command running in the terminal's foreground when a renewal cycle finds the reservation lost, and then returns the terminal to its caller, as [the wrapper lifetime](../../wrapper-lifetime.md#renewal-with---renew) describes. A Linux container cannot certify a macOS terminal, so the Docker suites (`tests/preview_with.rs` and the supervisor's unit tests) cover renewal without one.

The owner authorized this bounded probe class (git-stunts/locks#139, #266). The probe runs only in pseudo-terminal sessions it creates itself, never in the operator's own terminals, and does no host-wide campaign.

## Executable

The candidate is the preview built natively with `cargo build --locked --release --bin git-locks-preview` from commit `d23b8a5`, the PR branch merged with `main`. It is run directly, with no router. The report header records:

- the candidate's SHA-256 (`8ed730dd…f84616`);
- the SHA-256 of the `bin/git-locks` Bash reference that the probe uses for the administrative release (`039c8f9a…3df9dc`);
- the commit.

In the report, `<candidate>` stands for the candidate's directory, `<run>` for each attempt's temporary directory and `~` for the home directory.

- macOS 26.7.3 (25G342), arm64, kernel 25.6.0. The interactive caller is GNU Bash 5.3.20.

## Procedure

Command:

```sh
python3 docs/studies/rust-with-renew/probe.py --executable <candidate>/git-locks-preview --out docs/studies/rust-with-renew/evidence --repeat 3
```

The report is [evidence/native-renew-report.json](evidence/native-renew-report.json). The probe reuses the [child setpgid probe](../child-setpgid/README.md)'s terminal harness, the same one #266 used.

Each attempt does the following:

1. **Setup.** It gets its own repository, store and `GIT_LOCKS_CLOCK` test clock, with the test hooks on.
2. **Launch.** It runs `with --renew --ttl 3 --job w --holder alice x.md -- python3 command.py`, so a renewal cycle falls due one clock second after admission.
3. **The command takes the terminal.** It reports whether its own group holds the terminal's foreground, starts a `sleep` descendant, records every signal it receives, and blocks reading the terminal.
4. **The probe snapshots and releases.** It records the process tree and the foreground group, then releases the job administratively through the Bash reference: `release --job w`.
5. **The probe moves the clock** forward one second by renaming a new clock file into place. This is the only way time passes in the attempt.
6. **The probe waits on the terminal** for the wrapper's `lost` line, then reads the exit status at the next prompt.

Every wait is a line read from the terminal, or a process exit.

The native run has two conditions, with 3 attempts each:

- **Foreground, interactive Bash:** the wrapper is a job of an interactive Bash.
- **Caller without job control:** the wrapper runs under a `bash -c` started from that interactive shell. Nothing but the wrapper can give that `bash -c` the terminal back, so it checks from its own group whether it holds the terminal (`caller_owns_terminal_after`).

## Result

All 6 attempts passed every check.

| Condition | Command held the terminal | Lines | Exit | Command saw | Descendant | Store | Terminal after |
| --- | --- | --- | --- | --- | --- | --- | --- |
| foreground, interactive Bash | yes | `claimed`; `lost` (reason `missing`, `command_status` 143) | 125 | SIGTERM only, read nothing | ended | empty | shell |
| caller without job control | yes | same | 125 | same | ended | empty | the `bash -c` caller, then the shell |

These results match the documented stop sequence:

- The cycle that falls due finds the job missing and publishes nothing.
- The wrapper sends TERM to the command's group, and the command exits 143.
- Cleanup finds nothing left to release, so there is no `released` line.
- The wrapper prints one `lost` line with the command's status, and exits 125.

No attempt printed `with-failed`. The process snapshot shows the command leading its own group, which was the terminal's foreground group while it ran.

## Suspension under `tostop` (Linux and macOS)

[#299](https://github.com/git-stunts/locks/issues/299) asks whether the wrapper can stop itself with SIGTTOU by printing a renewal error while the command holds the terminal. It could, and deferring that line removes it. It was run on three platforms: Linux arm64 and x86-64 in the guarded Docker worker, and macOS 26.7.3 arm64 natively ([#581](https://github.com/git-stunts/locks/issues/581), [#582](https://github.com/git-stunts/locks/issues/582)).

Each attempt sets `stty tostop` in the interactive shell and starts the wrapper. Once the command holds the terminal, the probe sends Ctrl-Z, checks that the shell holds the terminal, sends `fg`, and waits until the command's group holds it again. Then the clock moves one second and a renewal cycle falls due:

- **Reservation lost:** the job was released administratively, as in the conditions above.
- **Failed renewal:** a competing `state.lock` in the store makes the publication fail. The command's TERM handler reports to the terminal and waits, and the probe removes the lock before letting it end.

| Binary | Conditions above | Reservation lost | Failed renewal |
| --- | --- | --- | --- |
| macOS arm64, [with the fix](evidence/macos-tostop-report.json) (`4857592e…29c1`, commit `dd78d90e`) | 6 of 6 pass | 3 of 3 pass | 3 of 3 pass |
| macOS arm64, [without it](evidence/macos-tostop-unfixed-report.json) (`0cf07cc8…d1f8`, commit `b3beefc1`) | 6 of 6 pass | 3 of 3 pass | 0 of 3 pass |
| Linux x86-64, [with the fix](evidence/linux-x86-64-tostop-report.json) (`f0e594ec…1278`, commit `dd78d90e`) | 6 of 6 pass | 3 of 3 pass | 3 of 3 pass |
| Linux x86-64, [without it](evidence/linux-x86-64-tostop-unfixed-report.json) (`96d5a55c…49c4`, commit `b3beefc1`) | 6 of 6 pass | 3 of 3 pass | 0 of 3 pass |
| Linux arm64, [with the fix](evidence/linux-tostop-report.json) (`14e7ce89…4808`, commit `ececaea5`) | 6 of 6 pass | 3 of 3 pass | 3 of 3 pass |
| Linux arm64, [without it](evidence/linux-tostop-unfixed-report.json) (`b9686e81…07c7`, `main` at `b3beefc1`) | 6 of 6 pass | 3 of 3 pass | 0 of 3 pass |

Without the fix, all three failed renewals on each platform stopped the wrapper before it had told the command to stop. The command kept running without a renewed lease. With the fix, the command gets TERM first, the wrapper prints `error` and then `with-failed` (reason `renewal`), exits 125, releases what it held, and the shell has the terminal again.

Build each binary statically as [development](../../development.md#rust-preview-binary) describes, place it in the checkout, and run:

```sh
python3 scripts/docker-run.py python3 docs/studies/rust-with-renew/probe.py --executable <candidate>/git-locks-preview --commit <commit> --out /work/artifacts/renew --label linux-tostop --repeat 3
```

The [terminal witness workflow](../../../.github/workflows/terminal-witness.yml) does this on Linux x86-64 whenever the probe, its harness or the workflow changes. On request, it also builds both macOS binaries.

The macOS run used those binaries and the probe's files fetched from GitHub by commit, in an empty directory under `/private/tmp`, so no Git Locks code ran from a working repository. `env -i` gave it its own home directory and no Git configuration, hooks or templates. `sandbox-exec` refused network access, reads under `/Users`, signals to other processes, and writes outside that directory other than to terminal devices; each refusal was checked first. Only `/bin/ps`, which is setuid, ran outside the sandbox.

The first macOS run without the fix hung in the probe itself, after it had recorded the failure: a killed macOS shell cannot exit while its terminal holds unread output. The probe now reads that output first, and both macOS reports come from the repaired probe.

## Limits

- Pseudo-terminals stand in for a terminal emulator, and the interactive caller is Bash, not zsh.
- Three attempts per condition can catch a frequent race, not a rare one.
- Only a `missing` loss and a failed renewal are probed on a terminal. Other losses are covered by the Linux suite: superseded, expired, a stalled Git read, and a command that exits during a cycle.
- No control build was run to show that a check fails without renewal. Without `--renew` the command blocks on the terminal and nothing stops it, so such a run waits instead of failing. The probe takes its terminal-ownership checks from #266, whose control showed that they detect a missing restore.
