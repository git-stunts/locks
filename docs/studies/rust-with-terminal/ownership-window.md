# Shell reacquisition during launch

The earlier native terminal receipts sample a command after handoff or hold a launching child after it has taken the terminal. Neither measurement places a shell action between the foreground query and the child’s transfer. PR [#508](https://github.com/git-stunts/locks/pull/508) examines the opposite direction, where the shell foregrounds a background job.

## Witness protocol

Use a new PTY session and three distinct process groups for the shell, wrapper and launching child. Give the wrapper the terminal. Have the child report its foreground observation over a separate channel and wait. Let the shell reacquire the terminal and read back its own group before releasing the child. Record the foreground group after the child’s transfer while all three groups still exist. Run an ordinary handoff control with identical synchronization and no shell reacquisition.

This protocol tests the terminal operations in isolation. Whether an interactive shell chooses that ordering during an actual preview launch requires separate evidence.

## Results and disposition

Run `python3 docs/studies/rust-with-terminal/ownership_window.py`. On macOS 26.7.3 (Darwin 25.6.0 arm64) and Linux 7.2.12-orbstack-00394-gbecdd6130068 (aarch64 container), the program printed these same two lines, control first:

```text
observed=wrapper before_transfer=wrapper after_transfer=child restored=shell
observed=wrapper before_transfer=shell after_transfer=child restored=shell
```

The shell, wrapper and child roles are Python processes. The child bases its transfer on its first observation. The shell checks the kernel’s foreground group after the transfer, then explicitly restores its own group for teardown. Pipes establish the ordering. The witness sends no Ctrl-Z and executes neither Bash nor the Rust binary.

In [the inspected launch gate](https://github.com/git-stunts/locks/blob/46ebdadfdddd2a11af5421136eae822b8317f5fe/crates/git-locks-core/src/bin/git-locks-preview/unix.rs#L770-L786), the child queries the foreground, reports the intended handoff and calls `give`. That helper blocks SIGTTOU around the set. POSIX permits a background caller blocking SIGTTOU to set its controlling terminal’s foreground group to a group in the same session. The setter takes a terminal and a destination group. It has no expected-current-group argument. The Linux interface documents the same rule. [POSIX tcsetpgrp](https://man7.org/linux/man-pages/man3/tcsetpgrp.3p.html) · [Linux tcgetpgrp and tcsetpgrp](https://man7.org/linux/man-pages/man3/tcgetpgrp.3.html)

Retain the current implementation and document a conditional handoff. If the shell regains the foreground in this interval, the child can supersede that decision. Moving the query closer to the set can shorten the interval but cannot make both operations atomic. A stronger guarantee requires an ordering agreement covering the shell’s own foreground changes, or evidence of a suitable platform primitive on every supported system. Before changing launch behavior, capture this ordering with an actual job-control shell and preview, including the wrapper’s stop and resume and the final foreground group. The isolated witness establishes neither how often that happens nor what an interactive user experiences.
