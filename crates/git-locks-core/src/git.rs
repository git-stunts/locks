//! Git CLI plumbing under the store's isolation policy.
//!
//! Mirrors `store_git` and `g` in `lib/040-the-store.sh`: inherited `GIT_*`
//! variables are removed except `GIT_LOCKS_*`; system and global configuration,
//! replace objects, lazy fetch, protocols and prompts are disabled; hooks and
//! fsmonitor are turned off on the command line; and `LC_ALL=C` keeps Git's
//! output byte-oriented and untranslated.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crate::retry::Clock;

pub(crate) const UPDATE_REF: &[&str] = &[
    "-c",
    "core.filesRefLockTimeout=0",
    "-c",
    "core.packedRefsTimeout=0",
    "update-ref",
    "--no-deref",
    "--stdin",
];

/// Variables set on every store Git process, after the inherited ones are filtered.
const ISOLATION: [(&str, &str); 7] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
];

/// Whether an inherited variable survives isolation.
fn inherited(name: &OsStr) -> bool {
    let name = name.as_encoded_bytes();
    !name.starts_with(b"GIT_") || name.starts_with(b"GIT_LOCKS_")
}

/// The most one Git call may take, measured on a clock.
#[derive(Clone)]
pub struct Budget {
    pub limit: Duration,
    pub clock: Arc<dyn Clock>,
}

impl fmt::Debug for Budget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Budget")
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

/// Runs `git` against one store with a fixed, explicit environment.
pub struct Runner {
    git_dir: Option<PathBuf>,
    environment: Vec<(OsString, OsString)>,
    /// Whether hooks and fsmonitor are turned off on the command line.
    overrides: bool,
    /// The budget of each call through [`Self::run`] and
    /// [`Self::run_with_input`]; `None` lets a call run until it ends.
    budget: Option<Budget>,
    /// Git's working directory, as `git -C <directory>` runs; `None` keeps
    /// this process's directory.
    directory: Option<PathBuf>,
}

impl Runner {
    pub fn new(git_dir: &Path, environment: &[(OsString, OsString)]) -> Self {
        Self {
            git_dir: Some(git_dir.to_path_buf()),
            ..Self::without_repository(environment)
        }
    }

    /// The same runner, killing each call through [`Self::run`] and
    /// [`Self::run_with_input`] that outlasts `budget`, which then fails
    /// with an error naming the budget.
    pub fn with_budget(mut self, budget: Option<Budget>) -> Self {
        self.budget = budget;
        self
    }

    /// The same runner with `directory` as Git's working directory, so input
    /// may name files in it by relative names. The `--git-dir` must then be
    /// absolute.
    pub fn in_directory(mut self, directory: &Path) -> Self {
        self.directory = Some(directory.to_path_buf());
        self
    }

    /// The same isolation without the hook and fsmonitor overrides, so Git
    /// reports the store's own configuration, as `doctor_hook_policy` runs
    /// `store_git` for its read-only configuration queries.
    pub fn configuration(git_dir: &Path, environment: &[(OsString, OsString)]) -> Self {
        Self {
            overrides: false,
            ..Self::new(git_dir, environment)
        }
    }

    /// The same isolation with no `--git-dir`, for `git init` of a new store.
    pub fn without_repository(environment: &[(OsString, OsString)]) -> Self {
        let mut kept: Vec<(OsString, OsString)> = environment
            .iter()
            .filter(|(name, _)| {
                inherited(name) && !ISOLATION.iter().any(|(fixed, _)| name == fixed)
            })
            .cloned()
            .collect();
        kept.extend(
            ISOLATION
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        Self {
            git_dir: None,
            environment: kept,
            overrides: true,
            budget: None,
            directory: None,
        }
    }

    pub(crate) fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)));
        if self.overrides {
            command.args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
            ]);
        }
        if let Some(path) = &self.git_dir {
            let mut git_dir = OsString::from("--git-dir=");
            git_dir.push(path);
            command.arg(git_dir);
        }
        if let Some(directory) = &self.directory {
            command.current_dir(directory);
        }
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    pub(crate) fn update_ref_command(&self) -> Command {
        self.command(UPDATE_REF)
    }

    pub(crate) fn gc_command(&self) -> Command {
        self.command(&[
            "-c",
            "gc.keepLargestPack=false",
            "-c",
            "gc.bigPackThreshold=0",
            "gc",
            "--prune=now",
            "--quiet",
        ])
    }

    pub(crate) fn count_output_lines(
        &self,
        args: &[&str],
    ) -> io::Result<(u64, ExitStatus, Vec<u8>)> {
        let mut child = self.command(args).spawn()?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("Git stdout is not piped"));
        };
        thread::scope(|scope| {
            // Drain stdout and stderr concurrently so neither pipe stalls Git.
            let counter = scope.spawn(move || count_newlines(BufReader::new(stdout)));
            let output = child.wait_with_output()?;
            let lines = counter
                .join()
                .map_err(|_| io::Error::other("Git output counter panicked"))??;
            Ok((lines, output.status, output.stderr))
        })
    }

    pub(crate) fn hash_file_names(&self, files: &[&[u8]]) -> io::Result<Output> {
        let mut child = self
            .command(&["hash-object", "--no-filters", "--stdin-paths"])
            .stdin(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take();
        thread::scope(|scope| {
            let sender = scope.spawn(|| {
                let mut input =
                    input.ok_or_else(|| io::Error::other("missing hash-object stdin"))?;
                for name in files {
                    input.write_all(name)?;
                    input.write_all(b"\n")?;
                }
                Ok::<_, io::Error>(())
            });
            let output = child.wait_with_output();
            sender
                .join()
                .map_err(|_| io::Error::other("backup hash input worker failed"))??;
            output
        })
    }

    /// Run `git ARGS` to completion with no input, or until its budget runs out.
    pub fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> io::Result<Output> {
        match &self.budget {
            None => self.command(args).output(),
            Some(budget) => self.within(args, &[], budget),
        }
    }

    /// Run `git ARGS` with `input` on stdin, written concurrently with reading
    /// the output so that neither pipe can fill and stall the other, until it
    /// ends or its budget runs out.
    pub fn run_with_input(&self, args: &[&str], input: Vec<u8>) -> io::Result<Output> {
        if let Some(budget) = &self.budget {
            return self.within(args, &input, budget);
        }
        let mut child = self.command(args).stdin(Stdio::piped()).spawn()?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("git stdin is not piped"))?;
        let writer = thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output()?;
        finish_input(writer, output)
    }

    /// Run `git ARGS` with `env` added and `input` on stdin, and kill the child
    /// once `bound`'s clock reaches its deadline. Output is read concurrently,
    /// as in [`Self::run_with_input`].
    pub fn run_bounded<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        env: &[(&str, &OsStr)],
        input: &[u8],
        bound: Option<(Instant, &dyn Clock)>,
        capture: Capture,
    ) -> Result<Output, Bounded> {
        let mut command = self.command(args);
        command.envs(env.iter().copied()).stdin(Stdio::piped());
        let merged = capture_output(&mut command, capture)?;
        #[cfg(unix)]
        if bound.is_some() {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        #[cfg(unix)]
        let (cancel, cancel_writer) = if bound.is_some() {
            let (reader, writer) = io::pipe().map_err(Bounded::Spawn)?;
            (Some(Arc::new(reader)), Some(writer))
        } else {
            (None, None)
        };
        #[cfg(not(unix))]
        let cancel: Option<Arc<io::PipeReader>> = None;
        let mut child = command.spawn().map_err(Bounded::Spawn)?;
        // Closing the command's copy lets the reader observe EOF after Git exits.
        drop(command);
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let stdout_cancel = cancel.clone();
        let stderr_cancel = cancel.clone();
        let readers = match (pipes, merged) {
            ((Some(stdin), Some(stdout), Some(stderr)), None) => Some((
                stdin,
                thread::spawn(move || drain(stdout, stdout_cancel)),
                Some(thread::spawn(move || drain(stderr, stderr_cancel))),
            )),
            ((Some(stdin), None, None), Some(merged)) => Some((
                stdin,
                thread::spawn(move || drain(merged, stdout_cancel)),
                None,
            )),
            _ => None,
        };
        let Some((stdin, stdout, stderr)) = readers else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Bounded::Io(io::Error::other("git pipes are not set up")));
        };
        let input = input.to_vec();
        let writer = thread::spawn(move || write_pipe(stdin, &input, cancel));
        let status = match bound {
            None => match child.wait() {
                Ok(status) => status,
                Err(error) => {
                    // Never leave an owned child behind.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Bounded::Io(error));
                }
            },
            Some((deadline, clock)) => {
                let io_finished = || {
                    writer.is_finished()
                        && stdout.is_finished()
                        && stderr.as_ref().is_none_or(thread::JoinHandle::is_finished)
                };
                match wait_for_completion(
                    &mut child,
                    deadline,
                    clock,
                    io_finished,
                    std::process::Child::try_wait,
                    kill_bounded_group,
                ) {
                    Ok(Some(status)) => status,
                    Ok(None) => {
                        #[cfg(unix)]
                        drop(cancel_writer);
                        child.wait().map_err(Bounded::Io)?;
                        let _ = (
                            writer.join(),
                            stdout.join(),
                            stderr.map(thread::JoinHandle::join),
                        );
                        return Err(Bounded::Deadline);
                    }
                    Err(error) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(Bounded::Io(error));
                    }
                }
            }
        };
        let joined = |reader: thread::JoinHandle<io::Result<Vec<u8>>>| {
            reader
                .join()
                .map_err(|_| io::Error::other("git output reader panicked"))?
        };
        let output = Output {
            status,
            stdout: joined(stdout).map_err(Bounded::Io)?,
            stderr: stderr
                .map(joined)
                .transpose()
                .map_err(Bounded::Io)?
                .unwrap_or_default(),
        };
        finish_input(writer, output).map_err(Bounded::Io)
    }

    /// One call under `budget`, from now on its clock. A call killed at the
    /// budget fails with the words the backend uses for a publication
    /// step's budget.
    fn within<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: &[u8],
        budget: &Budget,
    ) -> io::Result<Output> {
        let deadline = budget.clock.now().checked_add(budget.limit);
        self.run_bounded(
            args,
            &[],
            input,
            deadline.map(|deadline| (deadline, &*budget.clock)),
            Capture::Separate,
        )
        .map_err(|error| match error {
            Bounded::Spawn(error) | Bounded::Io(error) => error,
            Bounded::Deadline => io::Error::other(format!(
                "the Git call exceeded its {}-second budget and was terminated",
                budget.limit.as_secs()
            )),
        })
    }
}

// Only collect an exit status once every pipe worker can be joined. Until
// then even an exited leader reserves the ID used to signal its group.
fn wait_for_completion<C, T>(
    child: &mut C,
    deadline: Instant,
    clock: &dyn Clock,
    io_finished: impl Fn() -> bool,
    mut reap: impl FnMut(&mut C) -> io::Result<Option<T>>,
    terminate: impl FnOnce(&mut C) -> io::Result<()>,
) -> io::Result<Option<T>> {
    loop {
        if let Some(status) = completed_status(io_finished(), || reap(child))? {
            return Ok(Some(status));
        }
        let now = clock.now();
        if now >= deadline {
            terminate(child)?;
            return Ok(None);
        }
        clock.sleep(POLL.min(deadline - now));
    }
}

fn completed_status<T>(
    io_finished: bool,
    reap: impl FnOnce() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    if io_finished { reap() } else { Ok(None) }
}

#[cfg(unix)]
fn kill_bounded_group(child: &mut std::process::Child) -> io::Result<()> {
    let id = i32::try_from(child.id()).map_err(io::Error::other)?;
    match crate::unix_group::signal_private_group(id, libc::SIGKILL) {
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(()),
        result => result,
    }
}

#[cfg(not(unix))]
fn kill_bounded_group(child: &mut std::process::Child) -> io::Result<()> {
    child.kill()
}

/// How long a bounded run waits between checks of its child and its deadline.
const POLL: Duration = Duration::from_millis(2);

/// Whether Git's stdout and stderr have separate pipes or share one pipe
/// whose bytes are returned in [`Output::stdout`], in Git's write order.
#[derive(Clone, Copy)]
pub enum Capture {
    Separate,
    Combined,
}

/// Why a bounded run returned no output.
#[derive(Debug)]
pub enum Bounded {
    /// Git could not be started; it did nothing.
    Spawn(io::Error),
    /// Git started, and talking to it failed.
    Io(io::Error),
    /// Git started and was killed at the deadline.
    Deadline,
}

fn capture_output(
    command: &mut Command,
    capture: Capture,
) -> Result<Option<io::PipeReader>, Bounded> {
    Ok(match capture {
        Capture::Separate => None,
        Capture::Combined => {
            let (reader, writer) = io::pipe().map_err(Bounded::Spawn)?;
            let stderr = writer.try_clone().map_err(Bounded::Spawn)?;
            command.stdout(writer).stderr(stderr);
            Some(reader)
        }
    })
}

fn write_pipe(
    mut stdin: std::process::ChildStdin,
    input: &[u8],
    cancel: Option<Arc<io::PipeReader>>,
) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(cancel) = cancel {
        use std::os::fd::AsRawFd as _;
        // POLLOUT only promises one free byte; a blocking write of PIPE_BUF can
        // still wait after poll, and cancellation cannot interrupt that wait.
        crate::unix_pipe::set_nonblocking(stdin.as_raw_fd())?;
        let mut remaining = input;
        while !remaining.is_empty() {
            crate::unix_pipe::pipe_ready(&stdin, &cancel, libc::POLLOUT)?;
            let count = remaining.len().min(512); // POSIX minimum PIPE_BUF
            match stdin.write(&remaining[..count]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => remaining = &remaining[n..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
        return Ok(());
    }
    stdin.write_all(input)
}

#[cfg(unix)]
fn drain(
    mut pipe: impl Read + std::os::fd::AsRawFd,
    cancel: Option<Arc<io::PipeReader>>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if let Some(cancel) = cancel {
        let mut buf = [0; 8192];
        loop {
            crate::unix_pipe::pipe_ready(&pipe, &cancel, libc::POLLIN)?;
            match pipe.read(&mut buf) {
                Ok(0) => return Ok(bytes),
                Ok(n) => bytes.extend_from_slice(&buf[..n]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(not(unix))]
fn drain(mut pipe: impl Read, _: Option<Arc<io::PipeReader>>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn count_newlines(mut input: impl BufRead) -> io::Result<u64> {
    let mut lines = 0;
    loop {
        let bytes = input.fill_buf()?;
        if bytes.is_empty() {
            return Ok(lines);
        }
        lines = bytes
            .iter()
            .fold(lines, |lines, byte| lines + u64::from(*byte == b'\n'));
        let consumed = bytes.len();
        input.consume(consumed);
    }
}

fn finish_input(writer: thread::JoinHandle<io::Result<()>>, output: Output) -> io::Result<Output> {
    match writer
        .join()
        .map_err(|_| io::Error::other("git stdin writer panicked"))?
    {
        // Git stopped reading because it failed; its status and stderr say why.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe && !output.status.success() => {
            Ok(output)
        }
        Err(error) => Err(error),
        Ok(()) => Ok(output),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolation_filters_inherited_git_variables_and_keeps_git_locks_ones() {
        let environment: Vec<(OsString, OsString)> = [
            ("PATH", "/bin"),
            ("GIT_DIR", "/elsewhere"),
            ("GIT_CONFIG_GLOBAL", "/hostile"),
            ("GIT_LOCKS_STORE", "/store"),
            ("LC_ALL", "en_US.UTF-8"),
        ]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
        let runner = Runner::new(Path::new("/store"), &environment);
        let lookup = |wanted: &str| -> Vec<&OsString> {
            runner
                .environment
                .iter()
                .filter(|(name, _)| name == wanted)
                .map(|(_, value)| value)
                .collect()
        };
        assert_eq!(lookup("PATH"), [&OsString::from("/bin")]);
        assert!(lookup("GIT_DIR").is_empty());
        assert_eq!(lookup("GIT_CONFIG_GLOBAL"), [&OsString::from("/dev/null")]);
        assert_eq!(lookup("GIT_LOCKS_STORE"), [&OsString::from("/store")]);
        assert_eq!(lookup("LC_ALL"), [&OsString::from("C")]);
        assert_eq!(lookup("GIT_NO_REPLACE_OBJECTS"), [&OsString::from("1")]);
    }
}

#[cfg(test)]
mod invocation_tests {
    use super::*;

    /// The whole invocation: an isolated environment replacing the parent's,
    /// hooks and fsmonitor off, and the store as the only repository.
    #[test]
    fn command_is_the_complete_isolated_invocation() {
        let environment: Vec<(OsString, OsString)> = [
            ("PATH", "/bin"),
            ("GIT_CONFIG_NOSYSTEM", "0"),
            ("GIT_ALLOW_PROTOCOL", "file:ssh"),
            ("GIT_LOCKS_NOW", "7"),
        ]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
        let command = Runner::new(Path::new("/store"), &environment).command(&["ls-tree", "-r"]);
        let mut envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        envs.sort();
        let mut expected: Vec<(String, Option<String>)> = [
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_LOCKS_NOW", "7"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("LC_ALL", "C"),
            ("PATH", "/bin"),
        ]
        .iter()
        .map(|(name, value)| ((*name).to_owned(), Some((*value).to_owned())))
        .collect();
        expected.sort();
        assert_eq!(envs, expected);
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "--git-dir=/store",
                "ls-tree",
                "-r"
            ]
        );
        assert_eq!(command.get_program(), "git");
    }

    /// A configuration query keeps the isolated environment but drops the
    /// hook and fsmonitor overrides, which would hide the store's own values.
    #[test]
    fn configuration_queries_keep_isolation_without_overrides() {
        let environment = [(OsString::from("GIT_DIR"), OsString::from("/elsewhere"))];
        let command = Runner::configuration(Path::new("/store"), &environment).command(&[
            "config",
            "--get",
            "core.hooksPath",
        ]);
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            ["--git-dir=/store", "config", "--get", "core.hooksPath"]
        );
        assert!(
            command.get_envs().all(|(name, _)| name != "GIT_DIR"),
            "inherited Git variables are removed"
        );
    }
}

#[cfg(all(test, unix))]
mod bounded_tests;
