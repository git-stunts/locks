//! Stop and reap the initializer or pending publication before private cleanup.

use std::cell::OnceCell;
use std::io;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::thread;

use git_locks_core::BootstrapControl;

use crate::unix::{Group, GroupSignal, Signal, SignalChannel, SpawnError};

#[derive(Default)]
pub(crate) struct Initialize {
    channel: OnceCell<SignalChannel>,
}

impl Initialize {
    pub(crate) fn received(&self) -> Option<Signal> {
        self.channel.get().and_then(SignalChannel::received)
    }
}

impl BootstrapControl for Initialize {
    fn begin(&self) -> io::Result<()> {
        let channel = SignalChannel::install()?;
        self.channel
            .set(channel)
            .map_err(|_| io::Error::other("store initialization already started"))
    }

    fn interrupted(&self) -> bool {
        self.received().is_some()
    }

    fn run_step(&self, command: &mut Command) -> io::Result<Output> {
        let channel = self
            .channel
            .get()
            .ok_or_else(|| io::Error::other("store initialization has not started"))?;
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let (mut child, group) =
            Group::spawn(command, None, channel, None).map_err(|error| match error {
                SpawnError::Cancelled => io::ErrorKind::Interrupted.into(),
                SpawnError::Exec(error) | SpawnError::Gate(error) => error,
            })?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            stop(group, &mut child);
            return Err(io::Error::other("bootstrap command output is not piped"));
        };
        thread::scope(|scope| {
            let stdout = scope.spawn(|| read_all(stdout));
            let stderr = scope.spawn(|| read_all(stderr));
            let status = wait(&mut child, channel);
            if status.is_err() {
                stop(group, &mut child);
            }
            Ok(Output {
                status: status?,
                stdout: stdout
                    .join()
                    .map_err(|_| io::Error::other("bootstrap stdout reader panicked"))??,
                stderr: stderr
                    .join()
                    .map_err(|_| io::Error::other("bootstrap stderr reader panicked"))??,
            })
        })
    }
}

fn wait(child: &mut Child, channel: &SignalChannel) -> io::Result<ExitStatus> {
    loop {
        if channel.received().is_some() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        // Either a child exit or a cancellation wakes the channel.
        channel.wait(None)?;
    }
}

fn read_all(mut reader: impl io::Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn stop(group: Group, child: &mut Child) {
    let _ = group.signal(GroupSignal::Kill);
    let _ = child.wait();
}
