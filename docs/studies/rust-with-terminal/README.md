# The Rust preview's terminal receipts (git-stunts/locks#266)

The native macOS evidence that the Rust preview's `with` owns the terminal as [the wrapper lifetime](../../wrapper-lifetime.md#the-rust-previews-supervisor) says: the command holds the terminal's foreground while it runs, Ctrl-Z and `fg` keep that ownership, INT and TERM reach the command's group, a failed launch gives the terminal back, and a sandbox that forbids setuid binaries runs it without any `ps`. A Linux container cannot certify a macOS terminal; the Linux evidence is the Docker suites (`tests/preview_with.rs` and `test/wrapper-lifecycle.py`).

The owner authorized this bounded probe class on 2026-12-04 (git-stunts/locks#139 and #146): a dedicated pseudo-terminal session the probe creates itself, never the operator's own terminals, no host-wide campaign.

## Executables

The candidate is a directory holding the preview built natively from this branch (`cargo build --locked --release --bin git-locks-preview`) and a router named `git-locks` (the one in [development](../../development.md#rust-preview-binary)) that sends `with` and the other ported commands to the preview and everything else to `bin/git-locks`. Each report's header records the SHA-256 of every file in that directory; `<candidate>` stands for its path, `<run>` for each attempt's temporary directory and `~` for the home directory.

- macOS 26.7.3 (25G342), arm64, kernel 25.6.0; the interactive caller is GNU Bash 5.3.20.

## Terminal probe

`python3 docs/studies/child-setpgid/probe.py --executable <candidate>/git-locks --layout preview --out docs/studies/rust-with-terminal/evidence --label native-preview --repeat 3` ([evidence/native-preview-report.json](evidence/native-preview-report.json)): the [child setpgid probe](../child-setpgid/README.md#native-probe-procedure) with the preview's process layout and one added condition, `failed launch`, whose command does not exist, so the launching child takes the terminal and its `exec` then fails. 39 attempts, 3 per condition:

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
| failed launch | 127 | shell after | (none) | (none) | yes |
| no controlling terminal | 17 | none | piped input | ended | yes |
| job-control script | 17 | command's group | input | ended | yes |
| job-control script exporting `SHELLOPTS` | 17 | command's group | input | ended | yes |

No attempt printed job-control text or failed. The exported-`SHELLOPTS` row is the [#255](https://github.com/git-stunts/locks/issues/255) case: the preview starts no shell between itself and the command, so the command stays in the foreground.

## Sandbox that forbids setuid binaries

`python3 docs/studies/rust-with-terminal/sandbox.py --executable <candidate>/git-locks --out docs/studies/rust-with-terminal/evidence` ([evidence/native-sandbox-report.json](evidence/native-sandbox-report.json)) runs `with --job probe-1 --holder probe --ttl 30 x/ -- python3 command.py` under `sandbox-exec` in a pseudo-terminal it creates. Every seatbelt profile forbids executing a setuid binary (`forbidden-exec-sugid`), the denial behind [#125](https://github.com/git-stunts/locks/issues/125); the profile allows everything else and reports every exec, and `log stream` records the reports as the exec trace. A control run of `/bin/ps` under the same profile is refused (`Operation not permitted`, status 71) with one `forbidden-exec-sugid` denial.

Result: the command found itself in the terminal's foreground, read the typed line, and `with` exited with its status 7, with no `with-failed` line and the reservation released. The trace has 46 execs (the router, the preview, `git`, `mkdir`, `mktemp`, `mv` and the command) and no `ps` and no setuid denial.

## Limits

- Pseudo-terminals stand in for a terminal emulator; the interactive caller is Bash, not zsh.
- Three attempts per condition bound a frequent race, not a rare one. The launch window in which a Ctrl-Z can reach the wrapper between its foreground check and the child's handoff is a few instructions wide and is not probed.
- The exec trace comes from the sandbox's own reports, which cover processes inside the sandbox only, which is every process `with` starts.
