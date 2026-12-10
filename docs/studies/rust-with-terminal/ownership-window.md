# Shell reacquisition during launch

The earlier native terminal receipts sample a command after handoff or hold a launching child after it has taken the terminal. Neither measurement places a shell action between the foreground query and the child’s transfer. PR [#508](https://github.com/git-stunts/locks/pull/508) examines the opposite direction, where the shell foregrounds a background job.

## Witness protocol

Use a new PTY session and three distinct process groups for the shell, wrapper and launching child. Give the wrapper the terminal. Have the child report its foreground observation over a separate channel and wait. Let the shell reacquire the terminal and read back its own group before releasing the child. Record the foreground group after the child’s transfer while all three groups still exist. Run an ordinary handoff control with identical synchronization and no shell reacquisition.

This protocol tests the terminal operations in isolation. Whether an interactive shell chooses that ordering during an actual preview launch requires separate evidence.
