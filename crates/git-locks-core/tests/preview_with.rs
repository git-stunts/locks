//! `git-locks-preview with` (git-stunts/locks#265, and #266 on a terminal): the
//! preview admits, launches, supervises and cleans up; `bin/git-locks`
//! creates the fixtures and observes the store. Every wait is an event: a
//! line on a FIFO the test holds open, or process exit. When the wrapper
//! exits, a watcher writes `exited` to every FIFO the test waits on, so a
//! missing event fails the check instead of hanging it. Lease time is
//! `GIT_LOCKS_NOW`, or a `GIT_LOCKS_CLOCK` file the test moves; no test
//! sleeps or measures time. Linux only, as the guarded runner is.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");

/// A private directory with a store, removed when dropped.
struct Fixture {
    root: PathBuf,
    clock: Option<PathBuf>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A FIFO the test holds open for reading and writing, so neither side's
/// open ever blocks and a reader sees every line any writer sends.
struct Fifo {
    path: PathBuf,
    lines: BufReader<File>,
}

impl Fifo {
    fn open(path: PathBuf) -> Self {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("hold the FIFO");
        Self {
            path,
            lines: BufReader::new(file),
        }
    }

    /// The next line, without its newline; `exited` once the wrapper ended.
    fn line(&mut self) -> String {
        let mut line = String::new();
        self.lines.read_line(&mut line).expect("read the FIFO");
        line.trim_end().to_owned()
    }

    /// Write one line, which releases a command reading the FIFO.
    fn send(&self, line: &str) {
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .open(&self.path)
            .expect("open the FIFO for writing");
        writeln!(writer, "{line}").expect("write the FIFO");
    }
}

/// A running wrapper, watched until it exits.
struct Running {
    pid: u32,
    watcher: Option<JoinHandle<Output>>,
    cleanup: Child,
}

impl Running {
    fn watch(
        mut child: Child,
        terminal_input: Option<ChildStdin>,
        fifos: &[&Fifo],
        cleanup_signal: &str,
    ) -> Self {
        let pid = child.id();
        // Open the pidfd before the watcher can reap this owned child. The
        // helper cannot signal a process that later reuses the number.
        let cleanup = wrapper_cleanup(pid, &[cleanup_signal]).unwrap_or_else(|error| {
            let _ = child.kill();
            let _ = child.wait();
            panic!("protect the fixture-owned wrapper: {error}");
        });
        let paths: Vec<PathBuf> = fifos.iter().map(|fifo| fifo.path.clone()).collect();
        let watcher = std::thread::spawn(move || {
            let output = child.wait_with_output().expect("wait for the wrapper");
            drop(terminal_input);
            for path in paths {
                if let Ok(mut writer) = fs::OpenOptions::new().write(true).open(path) {
                    let _ = writeln!(writer, "exited");
                }
            }
            output
        });
        Self {
            pid,
            watcher: Some(watcher),
            cleanup,
        }
    }

    /// Send `signal` (a `kill` name) to the wrapper.
    fn signal(&self, signal: &str) {
        let sent = Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(self.pid.to_string())
            .status()
            .expect("run kill");
        assert!(sent.success());
    }

    fn output(mut self) -> Output {
        self.watcher
            .take()
            .expect("a watcher")
            .join()
            .expect("the watcher")
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut control) = self.cleanup.stdin.take() {
            let _ = control.write_all(b"stop\n");
        }
        let _ = self.cleanup.wait();
    }
}

/// Wait on Linux's stable process handle while the Rust watcher collects
/// streams. The cleanup signals address only the child this fixture owns.
fn wrapper_cleanup(pid: u32, signals: &[&str]) -> io::Result<Child> {
    let script = r"
import os, select, signal, sys
pidfd = os.pidfd_open(int(sys.argv[1]))
print('ready', flush=True)
if sys.stdin.readline() == 'stop\n':
    for name in sys.argv[2:]:
        try:
            signal.pidfd_send_signal(pidfd, getattr(signal, name))
        except ProcessLookupError:
            break
    select.select([pidfd], [], [])
";
    let mut helper = Command::new("python3")
        .args(["-c", script, &pid.to_string()])
        .args(signals)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut ready = String::new();
    let pipe = helper.stdout.take().expect("the readiness pipe");
    if BufReader::new(pipe).read_line(&mut ready).is_ok() && ready == "ready\n" {
        return Ok(helper);
    }
    drop(helper.stdin.take());
    let status = helper.wait()?;
    Err(io::Error::other(format!(
        "pidfd helper was not ready: {status}"
    )))
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-with-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create the fixture");
        Self { root, clock: None }
    }

    /// The same fixture with lease and wait time read from a clock file.
    fn with_clock_file(mut self) -> Self {
        let clock = self.root.join("clock");
        fs::write(&clock, "1000000").expect("write the clock");
        self.clock = Some(clock);
        self
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// A FIFO under the fixture, held open.
    fn fifo(&self, name: &str) -> Fifo {
        Fifo::open(self.fifo_path(name))
    }

    /// Create a FIFO without holding a descriptor open.
    fn fifo_path(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        let made = Command::new("mkfifo").arg(&path).status().expect("mkfifo");
        assert!(made.success());
        path
    }

    fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME")
            .collect();
        environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        environment.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
        environment.push(("LC_ALL".into(), "C".into()));
        environment.push(("GIT_LOCKS_TEST_HOOKS".into(), "1".into()));
        environment.push(("GIT_LOCKS_STORE".into(), self.path("store").into()));
        match &self.clock {
            Some(clock) => environment.push(("GIT_LOCKS_CLOCK".into(), clock.into())),
            None => environment.push(("GIT_LOCKS_NOW".into(), "1000000".into())),
        }
        environment
    }

    /// `bin/git-locks ARGS`, which every fixture and observation uses.
    fn reference(&self, args: &[&str]) -> Output {
        self.reference_command(args)
            .output()
            .expect("run bin/git-locks")
    }

    fn reference_command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("bash");
        command
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"))
            .args(args)
            .env_clear()
            .envs(self.environment())
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn ok(&self, args: &[&str]) {
        let output = self.reference(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// The preview's `with ARGS`, unstarted, every stream piped.
    fn with(&self, args: &[&str]) -> Command {
        self.preview("with", args)
    }

    fn preview(&self, verb: &str, args: &[&str]) -> Command {
        let mut command = Command::new(PREVIEW);
        command
            .arg(verb)
            .args(args)
            .env_clear()
            .envs(self.environment())
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Start `command` and write `exited` to each of `fifos` when it ends.
    fn watch(command: &mut Command, fifos: &[&Fifo]) -> Running {
        let child = command.spawn().expect("spawn with");
        Running::watch(child, None, fifos, "SIGKILL")
    }

    /// Nothing is held: no path reservation and no live slot of `gpu`.
    fn assert_empty(&self) {
        let list = self.reference(&["list"]);
        assert!(list.status.success() && list.stdout.is_empty(), "{list:?}");
        let gpu = self.reference(&["sem", "show", "gpu"]);
        if gpu.status.success() {
            assert!(
                String::from_utf8_lossy(&gpu.stdout).contains("\"live\":0"),
                "{gpu:?}"
            );
        }
    }
}

fn stderr_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Whether process `pid` still runs; a zombie has stopped running.
fn alive(pid: &str) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|text| {
        text.rsplit_once(')')
            .is_some_and(|(_, rest)| rest.split_whitespace().next() != Some("Z"))
    })
}

#[test]
fn the_command_keeps_its_streams_and_status() {
    let fixture = Fixture::new();
    let mut child = fixture
        .with(&[
            "--job",
            "w",
            "--holder",
            "h",
            "a.md",
            "--",
            "sh",
            "-c",
            "cat; echo to-stderr >&2; exit 17",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn with");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"preserved input\n")
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait for with");
    assert_eq!(output.status.code(), Some(17), "{output:?}");
    assert_eq!(output.stdout, b"preserved input\n");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"claimed","job":"w","holder":"h""#),
        "{lines:?}"
    );
    assert_eq!(lines[1], "to-stderr");
    assert_eq!(lines[2], r#"{"event":"released","job":"w","paths":1}"#);
    fixture.assert_empty();
}

#[test]
fn a_full_semaphore_never_starts_the_command() {
    let fixture = Fixture::new();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    fixture.ok(&["sem", "acquire", "gpu", "--job", "other", "--holder", "o"]);
    let marker = fixture.path("marker");
    let output = fixture
        .with(&[
            "--job",
            "w",
            "--holder",
            "h",
            "--sem",
            "gpu",
            "p.md",
            "--",
            "touch",
            marker.to_str().expect("UTF-8 path"),
        ])
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!marker.exists(), "the command ran without admission");
    assert_eq!(
        stderr_lines(&output),
        [r#"{"event":"refused","reason":"capacity","semaphore":"gpu","capacity":1,"live":1}"#]
    );
    let list = fixture.reference(&["list"]);
    assert!(list.stdout.is_empty(), "{list:?}");
}

#[test]
fn a_failing_ps_on_path_does_not_matter() {
    let fixture = Fixture::new();
    let shim = fixture.path("shim");
    fs::create_dir(&shim).expect("create the shim directory");
    fs::write(shim.join("ps"), "#!/bin/sh\nexit 1\n").expect("write the ps shim");
    fs::set_permissions(shim.join("ps"), fs::Permissions::from_mode(0o755)).expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&inherited)))
        .expect("join PATH");
    let output = fixture
        .with(&[
            "--job", "w", "--holder", "h", "x/", "--", "sh", "-c", "exit 7",
        ])
        .env("PATH", path)
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("with-failed"));
    fixture.assert_empty();
}

/// A wrapper whose command says `ready` and then waits for `go`.
fn held(fixture: &Fixture, claims: &[&str]) -> (Running, Fifo, Fifo) {
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let script = format!(
        "echo ready > '{}'; read -r _ < '{}'",
        ready.path.display(),
        gate.path.display()
    );
    let mut args = vec!["--job", "w", "--holder", "alice"];
    args.extend_from_slice(claims);
    args.extend_from_slice(&["--", "sh", "-c", &script]);
    let running = Fixture::watch(&mut fixture.with(&args), &[&ready]);
    assert_eq!(ready.line(), "ready");
    (running, ready, gate)
}

#[test]
fn an_administrative_release_is_lost_and_a_replacement_survives() {
    for replace in [false, true] {
        let fixture = Fixture::new();
        let (running, _ready, gate) = held(&fixture, &["x.md"]);
        fixture.ok(&["release", "--job", "w"]);
        if replace {
            fixture.ok(&["claim", "--job", "w", "--holder", "bob", "x.md"]);
        }
        gate.send("go");
        let output = running.output();
        assert_eq!(output.status.code(), Some(125), "{output:?}");
        let lost: Vec<String> = stderr_lines(&output)
            .into_iter()
            .filter(|line| line.starts_with(r#"{"event":"lost""#))
            .collect();
        let reason = if replace { "superseded" } else { "missing" };
        assert_eq!(lost.len(), 1, "{output:?}");
        assert!(
            lost[0].starts_with(&format!(
                r#"{{"event":"lost","reason":"{reason}","job":"w""#
            )) && lost[0].ends_with(r#","command_status":0}"#),
            "{lost:?}"
        );
        if replace {
            let show = fixture.reference(&["show", "--job", "w"]);
            assert!(
                String::from_utf8_lossy(&show.stdout).contains(r#""holder":"bob""#),
                "{show:?}"
            );
        } else {
            fixture.assert_empty();
        }
    }
}

#[test]
fn a_failed_cleanup_is_never_success() {
    let fixture = Fixture::new();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let (running, _ready, gate) = held(&fixture, &["--sem", "gpu", "x.md"]);
    let lock = fixture.path("store").join("refs/locks/state.lock");
    fs::write(&lock, "owned fault fixture").expect("write the lock");
    gate.send("go");
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lines = stderr_lines(&output);
    assert!(
        lines
            .iter()
            .any(|line| line.contains(r#""reason":"store-write""#)),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|line| line
            == r#"{"event":"with-failed","reason":"cleanup","job":"w","command_status":0}"#),
        "{lines:?}"
    );
    assert_eq!(
        fs::read_to_string(&lock).expect("read the lock"),
        "owned fault fixture"
    );
    fs::remove_file(&lock).expect("remove the lock");
}

#[test]
fn a_background_descendant_is_gone_when_with_returns() {
    let fixture = Fixture::new();
    let pidfile = fixture.path("pid");
    let script = format!("sleep 300 & echo $! > '{}'; exit 3", pidfile.display());
    let output = fixture
        .with(&[
            "--job", "w", "--holder", "h", "x.md", "--", "sh", "-c", &script,
        ])
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let pid = fs::read_to_string(&pidfile).expect("read the pid");
    assert!(
        !alive(pid.trim()),
        "the background descendant outlived with"
    );
    fixture.assert_empty();
}

#[test]
fn int_during_the_command_ends_with_130_after_cleanup() {
    let fixture = Fixture::new();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut ready = fixture.fifo("ready");
    let marker = fixture.path("interrupted");
    let script = format!(
        "trap 'kill $!; touch \"{}\"; exit 130' INT; sleep 300 & echo ready > '{}'; wait",
        marker.display(),
        ready.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&[
            "--job", "w", "--holder", "h", "--sem", "gpu", "x.md", "--", "sh", "-c", &script,
        ]),
        &[&ready],
    );
    assert_eq!(ready.line(), "ready");
    running.signal("INT");
    let output = running.output();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(marker.exists(), "INT never reached the command");
    let lines = stderr_lines(&output);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with(r#"{"event":"released","job":"w""#)),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("with-failed")),
        "{lines:?}"
    );
    fixture.assert_empty();
}

#[test]
fn a_term_resistant_command_is_killed_after_the_grace() {
    let fixture = Fixture::new().with_clock_file();
    let mut ready = fixture.fifo("ready");
    let mut stopping = fixture.fifo("stopping");
    let pidfile = fixture.path("pid");
    // TERM is ignored, by the shell and the sleeps it starts. The supervisor
    // sends CONT only after its grace has started, so the CONT trap is the
    // event that lets the test move the clock past the grace.
    let script = format!(
        "trap '' TERM; trap 'echo cont > \"{stopping}\"' CONT; echo $$ > '{pid}'; \
         echo ready > '{ready}'; while :; do sleep 300 & wait; done",
        stopping = stopping.path.display(),
        pid = pidfile.display(),
        ready = ready.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&[
            "--job", "w", "--holder", "h", "x.md", "--", "sh", "-c", &script,
        ]),
        &[&ready, &stopping],
    );
    assert_eq!(ready.line(), "ready");
    running.signal("TERM");
    assert_eq!(stopping.line(), "cont");
    fs::write(fixture.clock.as_ref().expect("clock"), "1000002").expect("move the clock");
    let output = running.output();
    assert_eq!(output.status.code(), Some(143), "{output:?}");
    let pid = fs::read_to_string(&pidfile).expect("read the pid");
    assert!(!alive(pid.trim()), "the TERM-resistant command survived");
    fixture.assert_empty();
}

#[test]
fn a_signal_pending_after_admission_prevents_launch() {
    let fixture = Fixture::new();
    let gate = fixture.path("read-gate");
    // The read gate announces each pause with a line on `<gate>.ready`.
    let mut paused = fixture.fifo("read-gate.ready");
    let marker = fixture.path("marker");
    let running = Fixture::watch(
        fixture
            .with(&[
                "--job",
                "w",
                "--holder",
                "h",
                "x.md",
                "--",
                "touch",
                marker.to_str().expect("UTF-8 path"),
            ])
            .env("GIT_LOCKS_PAUSE_AFTER_READ", &gate),
        &[&paused],
    );
    assert_eq!(paused.line(), "ready");
    running.signal("INT");
    fs::write(&gate, "").expect("open the read gate");
    let output = running.output();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(!marker.exists(), "a pending signal did not prevent launch");
    assert!(
        stderr_lines(&output)
            .iter()
            .any(|line| line.starts_with(r#"{"event":"claimed""#)),
        "admission did not publish: {output:?}"
    );
    fixture.assert_empty();
}

/// Normalize a `/proc/<pid>/status` signal-set line for this comparison.
/// glibc's `posix_spawn` and `fork` followed by `exec` can differ on
/// SIGCANCEL and SIGSETXID, the two signals reserved by glibc on Linux.
/// Keep the application signal bits, including real-time signals 34–64.
fn standard_signals(line: &str) -> String {
    const LIBC_RESERVED: u64 = (1 << (32 - 1)) | (1 << (33 - 1));
    let (key, mask) = line.split_once('\t').unwrap_or((line, "0"));
    let mask = u64::from_str_radix(mask.trim(), 16).expect("a hexadecimal mask");
    format!("{key}\t{:016x}", mask & !LIBC_RESERVED)
}

#[test]
fn standard_signal_filter_ignores_only_libc_reserved_bits() {
    assert_eq!(
        standard_signals("SigBlk:\tffffffffffffffff"),
        "SigBlk:\tfffffffe7fffffff"
    );
    assert_eq!(
        standard_signals("SigIgn:\t8000000380000000"),
        "SigIgn:\t8000000200000000"
    );
    assert_eq!(
        standard_signals("SigCgt:\t0000000000000002"),
        "SigCgt:\t0000000000000002"
    );
}

#[test]
fn the_command_gets_the_default_signal_mask_and_dispositions() {
    let fields = |status: &[u8]| -> Vec<String> {
        String::from_utf8_lossy(status)
            .lines()
            .filter(|line| {
                ["SigBlk:", "SigIgn:", "SigCgt:"]
                    .iter()
                    .any(|key| line.starts_with(key))
            })
            .map(standard_signals)
            .collect()
    };
    let fixture = Fixture::new();
    let direct = Command::new("cat")
        .arg("/proc/self/status")
        .output()
        .expect("run cat");
    let output = fixture
        .with(&[
            "--job",
            "w",
            "--holder",
            "h",
            "x.md",
            "--",
            "cat",
            "/proc/self/status",
        ])
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let wrapped = fields(&output.stdout);
    assert_eq!(wrapped.len(), 3, "{wrapped:?}");
    assert_eq!(wrapped, fields(&direct.stdout));
    assert!(wrapped[0].ends_with("0000000000000000"), "{wrapped:?}");
    assert!(wrapped[2].ends_with("0000000000000000"), "{wrapped:?}");
}

#[test]
fn a_caller_ignored_interrupt_stays_ignored_in_the_command() {
    let ignored = |status: &[u8]| -> String {
        String::from_utf8_lossy(status)
            .lines()
            .find(|line| line.starts_with("SigIgn:"))
            .map(standard_signals)
            .unwrap_or_default()
    };
    let fixture = Fixture::new();
    let direct = Command::new("sh")
        .args(["-c", "trap '' INT; exec cat /proc/self/status"])
        .output()
        .expect("run sh");
    let line = format!(
        "trap '' INT; exec '{PREVIEW}' with --job w --holder h x.md -- cat /proc/self/status"
    );
    let output = Command::new("sh")
        .args(["-c", &line])
        .env_clear()
        .envs(fixture.environment())
        .current_dir(&fixture.root)
        .stdin(Stdio::null())
        .output()
        .expect("run with under sh");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let wrapped = ignored(&output.stdout);
    assert_eq!(wrapped, ignored(&direct.stdout));
    let mask = u64::from_str_radix(wrapped.trim_start_matches("SigIgn:").trim(), 16)
        .expect("a hexadecimal mask");
    assert_ne!(mask & 0b10, 0, "INT is not ignored: {wrapped}");
    fixture.assert_empty();
}

#[test]
fn shell_builtins_and_exported_functions_need_an_explicit_shell_in_the_preview() {
    let fixture = Fixture::new();
    let command = "locks_cutover_fixture_function";
    let function = "BASH_FUNC_locks_cutover_fixture_function%%";
    let definition = "() { printf 'FUNCTION-RAN'; }";
    let reference = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks");
    for (program, expected_stdout) in [(":", b"".as_slice()), (command, b"FUNCTION-RAN")] {
        let args = ["--job", "w", "--holder", "h", "x.md", "--", program];
        let bash = Command::new("bash")
            .arg(&reference)
            .arg("with")
            .args(args)
            .env_clear()
            .envs(fixture.environment())
            .env(function, definition)
            .current_dir(&fixture.root)
            .stdin(Stdio::null())
            .output()
            .expect("run Bash reference");
        assert_eq!(bash.status.code(), Some(0), "{program}: {bash:?}");
        assert_eq!(bash.stdout, expected_stdout, "{program}: {bash:?}");
        fixture.assert_empty();

        let preview = fixture
            .with(&args)
            .env(function, definition)
            .output()
            .expect("run preview");
        assert_eq!(preview.status.code(), Some(127), "{program}: {preview:?}");
        assert!(preview.stdout.is_empty(), "{program}: {preview:?}");
        fixture.assert_empty();
    }
    let explicit = fixture
        .with(&[
            "--job",
            "w",
            "--holder",
            "h",
            "x.md",
            "--",
            "bash",
            "-c",
            "locks_cutover_fixture_function",
        ])
        .env(function, definition)
        .output()
        .expect("run preview with explicit Bash");
    assert_eq!(explicit.status.code(), Some(0), "{explicit:?}");
    assert_eq!(explicit.stdout, b"FUNCTION-RAN");
    fixture.assert_empty();
}

#[test]
fn path_lookup_skips_a_file_the_caller_cannot_execute() {
    let fixture = Fixture::new();
    let first = fixture.path("first");
    let second = fixture.path("second");
    for (directory, mode, status) in [(&first, 0o001, 4), (&second, 0o700, 9)] {
        fs::create_dir(directory).expect("create the PATH directory");
        let command = directory.join("path-fixture");
        fs::write(&command, format!("exit {status}\n")).expect("write the script");
        fs::set_permissions(&command, fs::Permissions::from_mode(mode)).expect("chmod");
    }
    let caller_can_execute = Command::new("test")
        .arg("-x")
        .arg(first.join("path-fixture"))
        .status()
        .expect("check the caller's access")
        .success();
    // Root may execute a file with any execute bit. The guarded non-root
    // run exercises the denial, and both cases check the caller's selection.
    let expected = if caller_can_execute { 4 } else { 9 };
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        [first, second]
            .into_iter()
            .chain(std::env::split_paths(&inherited)),
    )
    .expect("join PATH");
    let output = fixture
        .with(&["--job", "w", "--holder", "h", "x.md", "--", "path-fixture"])
        .env("PATH", path)
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    fixture.assert_empty();
}

#[test]
fn path_lookup_uses_empty_dot_and_relative_entries() {
    let fixture = Fixture::new();
    let relative = fixture.path("relative");
    fs::create_dir(&relative).expect("create the relative PATH directory");
    for (file, status) in [
        (fixture.path("path-fixture"), 4),
        (relative.join("path-fixture"), 9),
    ] {
        fs::write(&file, format!("exit {status}\n")).expect("write the script");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).expect("chmod");
    }
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    for (entry, status) in [("", 4), (".", 4), ("relative", 9)] {
        let path = std::env::join_paths(
            std::iter::once(PathBuf::from(entry)).chain(std::env::split_paths(&inherited)),
        )
        .expect("join PATH");
        let output = fixture
            .with(&["--job", "w", "--holder", "h", "x.md", "--", "path-fixture"])
            .env("PATH", path)
            .output()
            .expect("run with");
        assert_eq!(output.status.code(), Some(status), "{entry:?}: {output:?}");
        fixture.assert_empty();
    }
}

#[test]
fn path_lookup_uses_the_system_search_path_when_unset() {
    let fixture = Fixture::new();
    let decoy = fixture.path("sh");
    fs::write(&decoy, "exit 4\n").expect("write the local decoy");
    fs::set_permissions(&decoy, fs::Permissions::from_mode(0o700)).expect("chmod");
    let output = fixture
        .with(&[
            "--job", "w", "--holder", "h", "x.md", "--", "sh", "-c", "exit 9",
        ])
        .env_remove("PATH")
        .output()
        .expect("run with unset PATH");
    assert_eq!(output.status.code(), Some(9), "{output:?}");
    fixture.assert_empty();
}

#[test]
fn a_command_that_cannot_run_ends_like_the_shell_and_cleans_up() {
    let fixture = Fixture::new();
    let plain = fixture.path("plain");
    fs::write(&plain, "exit 9\n").expect("write the script");
    let script = fixture.path("script");
    fs::write(&script, "exit 9\n").expect("write the script");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
    let missing = fixture.path("missing");
    // Bare names resolve through PATH, as a shell resolves them: the
    // shebang-less script on PATH runs, never the decoy of the same name in
    // the working directory, and a missing interpreter reports status 127.
    let bin = fixture.path("bin");
    fs::create_dir(&bin).expect("create the PATH directory");
    for (name, body) in [
        ("bare-script", "exit 9\n"),
        ("bad-interpreter", "#!/nonexistent/interpreter\nexit 9\n"),
    ] {
        fs::write(bin.join(name), body).expect("write the script");
        fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    fs::write(fixture.path("bare-script"), "exit 4\n").expect("write the decoy");
    fs::set_permissions(
        fixture.path("bare-script"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&inherited)))
        .expect("join PATH");
    let cases = [
        ("no-such-command-anywhere", 127),
        (missing.to_str().expect("UTF-8 path"), 127),
        (plain.to_str().expect("UTF-8 path"), 126),
        (script.to_str().expect("UTF-8 path"), 9),
        ("bare-script", 9),
        ("bad-interpreter", 127),
    ];
    for (program, status) in cases {
        let output = fixture
            .with(&["--job", "w", "--holder", "h", "x.md", "--", program])
            .env("PATH", &path)
            .output()
            .expect("run with");
        assert_eq!(output.status.code(), Some(status), "{program}: {output:?}");
        let lines = stderr_lines(&output);
        assert!(
            lines
                .iter()
                .any(|line| line == r#"{"event":"released","job":"w","paths":1}"#),
            "{program}: {lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("with-failed")),
            "{program}: {lines:?}"
        );
        fixture.assert_empty();
    }
}

#[test]
fn term_during_the_wait_ends_with_143_and_takes_nothing() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    fixture.ok(&["claim", "--job", "blocker", "--holder", "o", "held.md"]);
    let mut paused = fixture.fifo("clock.ready");
    let marker = fixture.path("marker");
    let running = Fixture::watch(
        &mut fixture.with(&[
            "--job",
            "waiter",
            "--holder",
            "h",
            "--sem",
            "gpu",
            "--wait",
            "30",
            "held.md",
            "--",
            "touch",
            marker.to_str().expect("UTF-8 path"),
        ]),
        &[&paused],
    );
    assert_eq!(paused.line(), "1000001");
    running.signal("TERM");
    let output = running.output();
    assert_eq!(output.status.code(), Some(143), "{output:?}");
    assert!(!marker.exists(), "the command ran after TERM");
    let gpu = fixture.reference(&["sem", "show", "gpu"]);
    assert!(
        String::from_utf8_lossy(&gpu.stdout).contains("\"live\":0"),
        "{gpu:?}"
    );
    let show = fixture.reference(&["show", "--job", "blocker"]);
    assert!(show.status.success(), "{show:?}");
    let waiter = fixture.reference(&["show", "--job", "waiter"]);
    assert!(!waiter.status.success(), "{waiter:?}");
}

#[test]
fn abandoning_a_running_fixture_stops_its_owned_wrapper() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["claim", "--job", "blocker", "--holder", "o", "held.md"]);
    let mut paused = fixture.fifo("clock.ready");
    let running = Fixture::watch(
        &mut fixture.with(&[
            "--job", "waiter", "--holder", "h", "--wait", "30", "held.md", "--", "true",
        ]),
        &[&paused],
    );
    assert_eq!(paused.line(), "1000001");
    let pid = running.pid.to_string();
    drop(running);
    let survived = alive(&pid);
    if survived {
        // Let the original fixture exit even when the cleanup check fails.
        fixture.set_clock(START + 31);
    }
    assert_eq!(paused.line(), "exited");
    assert!(!survived, "the abandoned fixture left its wrapper alive");
}

fn admission_waiting_for_ready_reader(fixture: &Fixture, waiting: &Fifo) -> Running {
    fixture.ok(&["claim", "--job", "blocker", "--holder", "o", "held.md"]);
    Fixture::watch(
        &mut fixture.with(&[
            "--job", "waiter", "--holder", "h", "--wait", "30", "held.md", "--", "true",
        ]),
        &[waiting],
    )
}

#[test]
fn int_interrupts_admission_at_a_readerless_ready_fifo() {
    let fixture = Fixture::new().with_clock_file();
    let _ready = fixture.fifo_path("clock.ready");
    let mut waiting = fixture.fifo("clock.ready.waiting");
    let running = admission_waiting_for_ready_reader(&fixture, &waiting);
    assert_eq!(waiting.line(), "1000001");
    let root = fixture.root();
    running.signal("INT");
    eprintln!("admission reached its readerless ready FIFO and received INT");
    let output = running.output();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(
        output.stdout.is_empty() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        fixture.root(),
        root,
        "interrupted admission changed the root"
    );
}

#[test]
fn a_late_ready_fifo_reader_receives_the_admission_target() {
    let fixture = Fixture::new().with_clock_file();
    let ready = fixture.fifo_path("clock.ready");
    let mut waiting = fixture.fifo("clock.ready.waiting");
    let running = admission_waiting_for_ready_reader(&fixture, &waiting);
    assert_eq!(waiting.line(), "1000001");
    let mut reader = Fifo::open(ready);
    assert_eq!(reader.line(), "1000001");
    running.signal("INT");
    let output = running.output();
    assert_eq!(output.status.code(), Some(130), "{output:?}");
}

#[test]
fn term_interrupts_renewal_at_a_readerless_ready_fifo() {
    let fixture = Fixture::new().with_clock_file();
    let _ready = fixture.fifo_path("clock.ready");
    let mut waiting = fixture.fifo("clock.ready.waiting");
    let mut started = fixture.fifo("command-started");
    let control = fixture.fifo("command-control");
    let command = format!(
        "printf '%s\n' started > '{}'; exec cat '{}'",
        started.path.display(),
        control.path.display(),
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["x.md"], &command)),
        &[&started, &waiting],
    );
    assert_eq!(started.line(), "started");
    assert_eq!(waiting.line(), "1000001");
    running.signal("TERM");
    eprintln!("running renewal reached its readerless ready FIFO and received TERM");
    let output = running.output();
    assert_eq!(output.status.code(), Some(143), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        lines_with(&output, r#"{"event":"released""#),
        [r#"{"event":"released","job":"w","paths":1}"#],
    );
    fixture.assert_empty();
}

#[test]
fn a_stopped_command_stops_the_wrapper_until_it_is_continued() {
    // Under `set -m`, Bash's `wait` (without `-f`) returns when the job
    // stops, with 128 plus SIGSTOP: the stop itself is the event.
    let fixture = Fixture::new();
    let line = format!(
        "set -m; '{PREVIEW}' with --job w --holder h x.md -- sh -c 'kill -STOP $$; exit 5' & \
         wait $!; echo \"stopped=$?\"; kill -CONT %1; wait $!; echo \"exit=$?\""
    );
    let output = Command::new("bash")
        .args(["-c", &line])
        .env_clear()
        .envs(fixture.environment())
        .current_dir(&fixture.root)
        .stdin(Stdio::null())
        .output()
        .expect("run with under bash");
    let text = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines, ["stopped=147", "exit=5"], "{output:?}");
    let events = stderr_lines(&output);
    assert!(
        events
            .iter()
            .any(|line| line == r#"{"event":"released","job":"w","paths":1}"#),
        "{events:?}"
    );
    fixture.assert_empty();
}

struct TstpDriver {
    ready: Fifo,
    finish: Fifo,
    phase: Fifo,
    resume: Fifo,
}

impl TstpDriver {
    fn new(fixture: &Fixture) -> Self {
        Self {
            ready: fixture.fifo("command-ready"),
            finish: fixture.fifo("finish-command"),
            phase: fixture.fifo("wrapper-phase"),
            resume: fixture.fifo("resume-wrapper"),
        }
    }

    fn start(&self, fixture: &Fixture, phase: &str) -> Running {
        // Bash owns the wrapper job and sends TSTP to that PID alone after the
        // command announces startup. Job-control wait reports the actual stop.
        let driver = r#"
set -m
trap '' HUP
cleanup_driver() {
    trap '' TERM
    # The driver has at most two jobs: the wrapper and the TSTP sender.
    # Resume a stopped job so it can handle TERM and complete its cleanup.
    for job in %1 %2; do
        kill -TERM "$job" 2>/dev/null
        kill -CONT "$job" 2>/dev/null
    done
    wait -f %2 2>/dev/null
    wait -f "${wrapper:-%1}" 2>/dev/null
    printf 'reaped=%s\n' "$?" >"$1"
    exit 143
}
trap 'cleanup_driver "$4"' TERM
"$1" with --job w --holder h x.md -- sh -c '
    printf "ready\n" >"$1"
    IFS= read -r _ <"$2"
    exit 5
' command "$2" "$3" &
wrapper=$!
printf '%s\n' "$wrapper" >"$6"
if [[ "$7" == running ]]; then
    IFS= read -r _ <"$2"
    printf 'running\n' >"$4"
    wait -f "$wrapper"
    exit "$?"
fi
(
    IFS= read -r _ <"$2"
    kill -TSTP "$wrapper"
) &
sender=$!
wait "$wrapper"
status=$?
case "$status" in
    147|148)
        wait "$sender"
        printf '%s\n' "$status" >"$4"
        IFS= read -r _ <"$5"
        kill -CONT "$wrapper"
        wait -f "$wrapper"
        exit "$?" ;;
    *)
        kill -KILL "$sender" 2>/dev/null
        wait "$sender" 2>/dev/null
        exit "$status" ;;
esac
"#;
        let child = Command::new("bash")
            .args(["-c", driver, "driver", PREVIEW])
            .args([
                &self.ready.path,
                &self.finish.path,
                &self.phase.path,
                &self.resume.path,
            ])
            .arg(fixture.path("wrapper.pid"))
            .arg(phase)
            .env_clear()
            .envs(fixture.environment())
            .current_dir(&fixture.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the job-control driver");
        Running::watch(child, None, &[&self.phase], "SIGTERM")
    }
}

#[test]
fn tstp_to_the_wrapper_suspends_the_job_and_continues_it_with_the_reservation() {
    let fixture = Fixture::new();
    let mut tstp = TstpDriver::new(&fixture);
    let running = tstp.start(&fixture, "stopped");
    let stop = tstp.phase.line();
    let held = fixture.reference(&["show", "--job", "w"]);
    tstp.resume.send("resume");
    tstp.finish.send("finish");
    let output = running.output();
    // 147 is SIGSTOP after handling TSTP. The default TSTP action stops only
    // the wrapper and reports 148 instead.
    assert_eq!(stop, "147", "{output:?}");
    assert!(held.status.success(), "{held:?}");
    assert_eq!(output.status.code(), Some(5), "{output:?}");
    fixture.assert_empty();
}

fn abandon_tstp_driver(phase: &str, announcement: &str) {
    let fixture = Fixture::new();
    let mut tstp = TstpDriver::new(&fixture);
    let driver = tstp.start(&fixture, phase);
    assert_eq!(tstp.phase.line(), announcement);
    let wrapper = fs::read_to_string(fixture.path("wrapper.pid")).expect("the driver's child PID");
    let wrapper = wrapper.trim();
    assert_eq!(stat(wrapper)[1], driver.pid.to_string());
    let pid = wrapper.parse().expect("numeric wrapper PID");
    let mut fallback = wrapper_cleanup(pid, &["SIGTERM", "SIGCONT"]).expect("protect test cleanup");
    drop(driver);
    let survived = alive(wrapper);
    if let Some(mut control) = fallback.stdin.take()
        && survived
    {
        control
            .write_all(b"stop\n")
            .expect("clean a surviving fixture");
    }
    assert!(fallback.wait().expect("wait for fixture cleanup").success());
    assert!(!survived, "the driver's abandoned {phase} wrapper survived");
    assert_eq!(tstp.phase.line(), "reaped=143");
    assert_eq!(tstp.phase.line(), "exited");
    fixture.assert_empty();
}

#[test]
fn abandoning_the_tstp_driver_cleans_up_its_stopped_wrapper() {
    abandon_tstp_driver("stopped", "147");
}

#[test]
fn abandoning_the_tstp_driver_cleans_up_its_running_wrapper() {
    abandon_tstp_driver("running", "running");
}

/// `/proc/<pid>/stat` fields after the command name: state, ppid, pgrp,
/// session, `tty_nr` and tpgid (the terminal's foreground group) first.
fn stat(pid: &str) -> Vec<String> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).expect("read the process status");
    let (_, rest) = text.rsplit_once(')').expect("a stat line");
    rest.split_whitespace().map(str::to_owned).collect()
}

/// A shell script that prints `foreground` when the process running it is
/// in its terminal's foreground group, and `background` otherwise.
const OWNER: &str = "set -- $(cat /proc/$$/stat)\n\
                     if [ \"$5\" = \"$8\" ]; then echo foreground; else echo background; fi\n";

/// Run `line` under `script` (util-linux), whose shell runs in a new session
/// with the pseudo-terminal as its controlling terminal, in the foreground
/// and without job control. `input` is typed on the terminal at once, and
/// `exited` is written to each of `fifos` when `script` ends.
fn in_terminal(fixture: &Fixture, line: &str, input: &[u8], fifos: &[&Fifo]) -> Running {
    let mut child = Command::new("script")
        .args(["-q", "-e", "-c", line, "/dev/null"])
        .env_clear()
        .envs(fixture.environment())
        .current_dir(&fixture.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn script");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(input).expect("type on the terminal");
    // The terminal's input stays open until the session ends.
    Running::watch(child, Some(stdin), fifos, "SIGKILL")
}

/// The terminal's lines, without carriage returns.
fn terminal_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim_end_matches('\r').to_owned())
        .collect()
}

/// The line after `marker`, which must be present.
fn after<'l>(lines: &'l [String], marker: &str) -> Option<&'l str> {
    let at = lines
        .iter()
        .position(|line| line == marker)
        .unwrap_or_else(|| panic!("no {marker}: {lines:?}"));
    lines.get(at + 1).map(String::as_str)
}

#[test]
fn a_terminal_command_owns_the_foreground_before_it_reads() {
    // git-stunts/locks#266. The command checks that it is in the foreground
    // before it reads, so a missing handoff ends it (status 9) instead of
    // stopping it on SIGTTIN; the input was typed before it started. After
    // the wrapper, the caller's shell owns the terminal again. The second
    // invocation redirects all three streams, so the terminal is /dev/tty.
    let fixture = Fixture::new();
    fs::write(fixture.path("owner.sh"), OWNER).expect("write owner.sh");
    fs::write(
        fixture.path("reader.sh"),
        "set -- $(cat /proc/$$/stat)\n[ \"$5\" = \"$8\" ] || exit 9\n\
         IFS= read -r line; echo \"read:$line\"; exit 4\n",
    )
    .expect("write reader.sh");
    let redirected = fixture.path("redirected");
    let line = format!(
        "'{PREVIEW}' with --job w --holder h x.md -- sh reader.sh; echo \"status=$?\"; sh owner.sh; \
         '{PREVIEW}' with --job w --holder h x.md -- sh owner.sh </dev/null >'{out}' 2>/dev/null; \
         echo \"redirected=$?\"; sh owner.sh",
        out = redirected.display()
    );
    let output = in_terminal(&fixture, &line, b"typed\n", &[]).output();
    let lines = terminal_lines(&output);
    assert!(lines.iter().any(|line| line == "read:typed"), "{lines:?}");
    assert_eq!(after(&lines, "status=4"), Some("foreground"), "{lines:?}");
    assert_eq!(
        after(&lines, "redirected=0"),
        Some("foreground"),
        "{lines:?}"
    );
    assert_eq!(
        fs::read_to_string(&redirected).expect("read the redirected output"),
        "foreground\n"
    );
    assert!(
        !lines.iter().any(|line| line.contains("with-failed")),
        "{lines:?}"
    );
    fixture.assert_empty();
}

/// A terminal invocation held in its launch gate (`GIT_LOCKS_PAUSE_IN_LAUNCH`
/// under the test hooks).
struct Gated {
    running: Running,
    ready: Fifo,
    /// The wrapper's PID. `script`'s shell has no job control, so the wrapper
    /// stays in that shell's group, the terminal's foreground group.
    wrapper: String,
    marker: PathBuf,
}

/// Start `with` on a terminal with the launch gate `gate`, and wait until
/// the launching child announces that the gate is closed.
fn gated(fixture: &Fixture, gate: &Fifo) -> Gated {
    fs::write(fixture.path("owner.sh"), OWNER).expect("write owner.sh");
    let mut ready = fixture.fifo("launch.ready");
    let pidfile = fixture.path("wrapper.pid");
    let marker = fixture.path("marker");
    let line = format!(
        "export GIT_LOCKS_PAUSE_IN_LAUNCH='{gate}'; \
         sh -c 'echo $$ > \"{pid}\"; exec \"{PREVIEW}\" with --job w --holder h x.md -- touch \"{marker}\"'; \
         echo \"status=$?\"; sh owner.sh",
        gate = gate.path.display(),
        pid = pidfile.display(),
        marker = marker.display()
    );
    let running = in_terminal(fixture, &line, b"", &[&ready]);
    assert_eq!(ready.line(), "closed", "the launch gate never closed");
    let wrapper = fs::read_to_string(&pidfile)
        .expect("read the wrapper PID")
        .trim()
        .to_owned();
    Gated {
        running,
        ready,
        wrapper,
        marker,
    }
}

impl Gated {
    /// The launching child, which already leads the terminal's foreground
    /// group although it has not executed the command.
    fn child_owns_the_terminal(&self) -> String {
        let wrapper = stat(&self.wrapper);
        let foreground = wrapper[5].clone();
        assert_ne!(foreground, wrapper[2], "the wrapper kept the terminal");
        assert_eq!(
            stat(&foreground)[1],
            self.wrapper,
            "the foreground group is not led by the wrapper's child"
        );
        foreground
    }

    /// Wait for the session; `status` is followed by a restored terminal,
    /// the command never ran, the launching child is gone and nothing is
    /// held.
    fn finish(self, fixture: &Fixture, status: &str, child: &str) -> Vec<String> {
        let output = self.running.output();
        drop(self.ready);
        let lines = terminal_lines(&output);
        assert_eq!(
            after(&lines, status),
            Some("foreground"),
            "the terminal was not restored: {lines:?}"
        );
        assert!(!self.marker.exists(), "the command ran");
        assert!(!alive(child), "the launching child survived");
        fixture.assert_empty();
        lines
    }
}

const LAUNCH_FAILED: &str =
    r#"{"event":"with-failed","reason":"launch","job":"w","command_status":null}"#;

#[test]
fn a_cancellation_while_the_launch_gate_is_closed_restores_the_terminal() {
    let fixture = Fixture::new();
    let gate = fixture.fifo("launch");
    let gated = gated(&fixture, &gate);
    let child = gated.child_owns_the_terminal();
    let sent = Command::new("kill")
        .args(["-INT", &gated.wrapper])
        .status()
        .expect("run kill");
    assert!(sent.success());
    let lines = gated.finish(&fixture, "status=130", &child);
    assert!(
        !lines.iter().any(|line| line.contains("with-failed")),
        "{lines:?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with(r#"{"event":"released","job":"w""#)),
        "{lines:?}"
    );
}

#[test]
fn cleanup_preserves_another_jobs_expired_slot() {
    for preview in [false, true] {
        let fixture = Fixture::new().with_clock_file();
        fixture.ok(&["sem", "create", "pool", "--capacity", "2"]);
        fixture.ok(&[
            "sem", "acquire", "pool", "--job", "other", "--holder", "bob", "--ttl", "1",
        ]);
        let clock = fixture.path("clock");
        let args = [
            "--job",
            "own",
            "--holder",
            "alice",
            "--ttl",
            "60",
            "--sem",
            "pool",
            "--",
            "sh",
            "-c",
            "printf '1000002\\n' > \"$1\"",
            "move-clock",
            clock.to_str().expect("UTF-8 clock path"),
        ];
        let output = if preview {
            fixture.with(&args).output().expect("run preview with")
        } else {
            let arguments = ["with"].into_iter().chain(args).collect::<Vec<_>>();
            fixture.reference(&arguments)
        };
        assert!(output.status.success(), "preview {preview}: {output:?}");
        assert_eq!(
            fixture.store_git(&[
                "ls-tree",
                "-r",
                "--name-only",
                "refs/locks/state",
                "sem/pool/slots"
            ]),
            "sem/pool/slots/other",
            "preview {preview} changed another job's expired slot"
        );
    }
}

// ------------------------------------------------- with --renew (#78)
//
// Every renewal test runs on the test clock with TTL 3, so a cycle falls due
// one second of the clock after the last (`TTL / 3`). The wrapper announces
// on `clock.ready` the clock reading at which its next cycle falls due, once
// after each cycle and once after it reads a stepped clock; the test moves
// the clock only after an announcement, so each announcement is the event
// that the previous cycle ended.

impl Fixture {
    /// Move the test clock in one rename, so no reader sees a partial write.
    fn set_clock(&self, value: u64) {
        let clock = self.clock.as_ref().expect("a clock file");
        let staged = self.path("clock.next");
        fs::write(&staged, format!("{value}\n")).expect("write the clock");
        fs::rename(&staged, clock).expect("move the clock");
    }

    /// Move the test clock from `now` past the two-second grace the wrapper
    /// started when it sent TERM. Under the test clock the grace runs on the
    /// file. When the wrapper can establish that no member still runs, it
    /// returns early and ignores this move. Otherwise the move lets the
    /// grace finish even in a container whose PID 1 never reaps orphans.
    fn end_grace(&self, now: u64) {
        self.set_clock(now + 2);
    }

    /// `git ARGS` in the store.
    fn store_git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("--git-dir")
            .arg(self.path("store"))
            .args(args)
            .env_clear()
            .envs(self.environment())
            .stdin(Stdio::null())
            .output()
            .expect("run git");
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    }

    /// The root `refs/locks/state` names.
    fn root(&self) -> String {
        self.store_git(&["rev-parse", "refs/locks/state"])
    }

    /// The entries that differ between two roots, without the path index.
    fn changed(&self, before: &str, after: &str) -> Vec<String> {
        let mut changed: Vec<String> = self
            .store_git(&["diff-tree", "-r", "--name-only", before, after])
            .lines()
            .filter(|entry| !entry.starts_with("paths/"))
            .map(str::to_owned)
            .collect();
        changed.sort();
        changed
    }

    /// The `expires` field of `entry` in `root`.
    fn expires(&self, root: &str, entry: &str) -> u64 {
        let text = self.store_git(&["cat-file", "-p", &format!("{root}:{entry}")]);
        text.lines()
            .find_map(|line| line.strip_prefix("expires: "))
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{entry} has no expiry: {text}"))
    }
}

/// The lease and test clock reading every renewal test starts at.
const START: u64 = 1_000_000;

/// The arguments of `with [--renew] --ttl 3 --job w --holder alice CLAIMS --
/// sh -c SCRIPT`.
fn renewal_args<'a>(renew: bool, claims: &[&'a str], script: &'a str) -> Vec<&'a str> {
    let mut args = Vec::new();
    if renew {
        args.push("--renew");
    }
    args.extend_from_slice(&["--ttl", "3", "--job", "w", "--holder", "alice"]);
    args.extend_from_slice(claims);
    args.extend_from_slice(&["--", "sh", "-c", script]);
    args
}

fn lines_with(output: &Output, prefix: &str) -> Vec<String> {
    stderr_lines(output)
        .into_iter()
        .filter(|line| line.starts_with(prefix))
        .collect()
}

#[test]
fn renewal_keeps_every_member_held_for_three_ttls_in_one_update_per_cycle() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let script = format!(
        "echo ready > '{}'; read -r _ < '{}'; exit 5",
        ready.path.display(),
        gate.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["--sem", "gpu", "x.md"], &script)),
        &[&ready, &announced],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    let mut before = fixture.root();
    // Three TTLs, one clock second at a time.
    for at in START + 1..=START + 9 {
        fixture.set_clock(at);
        assert_eq!(announced.line(), (at + 1).to_string(), "the cycle at {at}");
        let after = fixture.root();
        assert_eq!(
            fixture.changed(&before, &after),
            ["jobs/w", "sem/gpu/slots/w"],
            "the cycle at {at} did not move both members in one update"
        );
        assert_eq!(fixture.expires(&after, "jobs/w"), at + 3);
        assert_eq!(fixture.expires(&after, "sem/gpu/slots/w"), at + 3);
        let check = fixture.reference(&["check", "x.md"]);
        assert!(
            String::from_utf8_lossy(&check.stdout)
                .starts_with(r#"{"path":"x.md","state":"held","holder":"alice","job":"w""#),
            "x.md is not held at {at}: {check:?}"
        );
        let gpu = fixture.reference(&["sem", "show", "gpu"]);
        assert!(
            String::from_utf8_lossy(&gpu.stdout).contains(r#""live":1"#),
            "the slot is not live at {at}: {gpu:?}"
        );
        before = after;
    }
    gate.send("go");
    let output = running.output();
    assert_eq!(output.status.code(), Some(5), "{output:?}");
    assert!(
        lines_with(&output, r#"{"event":"lost""#).is_empty(),
        "{output:?}"
    );
    assert_eq!(
        lines_with(&output, r#"{"event":"released""#).len(),
        2,
        "{output:?}"
    );
    fixture.assert_empty();
}

/// Each tick is a completed renewal. Ties release the reservation before the
/// child exits, while the next renewal is still held on the injected clock.
fn run_renewal_schedule(child_tick: u64, release_tick: u64, replace: bool) {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let mut term = fixture.fifo("term");
    let gate = fixture.fifo("gate");
    let script = format!(
        "trap 'echo term > \"{term}\"; exit 143' TERM; echo ready > '{ready}'; \
         read -r _ < '{gate}'; exit 17",
        term = term.path.display(),
        ready = ready.path.display(),
        gate = gate.path.display(),
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["x.md"], &script)),
        &[&ready, &announced, &term],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    for tick in 1..=child_tick.min(release_tick) {
        fixture.set_clock(START + tick);
        assert_eq!(announced.line(), (START + tick + 1).to_string());
        assert_eq!(fixture.expires(&fixture.root(), "jobs/w"), START + tick + 3);
    }

    if child_tick < release_tick {
        gate.send("exit");
        let output = running.output();
        assert_eq!(output.status.code(), Some(17), "{output:?}");
        assert_eq!(
            lines_with(&output, r#"{"event":"released""#),
            [r#"{"event":"released","job":"w","paths":1}"#]
        );
        fixture.assert_empty();
        return;
    }
    fixture.ok(&["release", "--job", "w"]);
    if replace {
        fixture.ok(&["claim", "--job", "w", "--holder", "bob", "x.md"]);
    }
    let after_release = fixture.root();
    let status = if child_tick == release_tick {
        gate.send("exit");
        17
    } else {
        fixture.set_clock(START + release_tick + 1);
        assert_eq!(term.line(), "term");
        fixture.end_grace(START + release_tick + 1);
        143
    };
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let reason = if replace { "superseded" } else { "missing" };
    let lost = lines_with(&output, r#"{"event":"lost""#);
    assert_eq!(lost.len(), 1, "{output:?}");
    assert!(
        lost[0].contains(&format!(r#""reason":"{reason}""#))
            && lost[0].ends_with(&format!(r#","command_status":{status}}}"#)),
        "child tick {child_tick}, release tick {release_tick}, replacement {replace}: {lost:?}"
    );
    assert!(lines_with(&output, r#"{"event":"released""#).is_empty());
    assert_eq!(
        fixture.root(),
        after_release,
        "cleanup changed the competing root"
    );
}

#[test]
fn seeded_child_durations_and_releases_across_renewal_cycles() {
    use git_locks_core::{Random, SplitMix64};
    // Eight reproducible schedules span child-first, loss before the next
    // renewal, and loss detected at child exit, with and without replacement.
    let mut random = SplitMix64::new(308);
    for _ in 0..8 {
        let child_tick = random.next_u64() % 4;
        let release_tick = random.next_u64() % 4;
        let replace = random.next_u64() % 2 == 1;
        run_renewal_schedule(child_tick, release_tick, replace);
    }
}

#[test]
fn without_renew_the_same_run_is_lost_at_cleanup() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let script = format!(
        "echo ready > '{}'; read -r _ < '{}'; exit 5",
        ready.path.display(),
        gate.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(false, &["--sem", "gpu", "x.md"], &script)),
        &[&ready],
    );
    assert_eq!(ready.line(), "ready");
    let admitted = fixture.root();
    fixture.set_clock(START + 9);
    gate.send("go");
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lost = lines_with(&output, r#"{"event":"lost""#);
    assert_eq!(lost.len(), 2, "{output:?}");
    assert!(
        lost.iter()
            .all(|line| line.contains(r#""reason":"expired""#)
                && line.contains(r#""command_status":5"#)),
        "{lost:?}"
    );
    assert_ne!(fixture.root(), admitted);
    fixture.assert_empty();
}

#[test]
fn a_replacement_stops_the_command_at_the_next_cycle_as_superseded() {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let mut term = fixture.fifo("term");
    let script = format!(
        "trap 'echo term > \"{term}\"; exit 143' TERM; echo ready > '{ready}'; \
         while :; do sleep 300 & wait; done",
        term = term.path.display(),
        ready = ready.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["x.md"], &script)),
        &[&ready, &announced, &term],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    fixture.ok(&["release", "--job", "w"]);
    fixture.ok(&["claim", "--job", "w", "--holder", "bob", "x.md"]);
    // One interval: the cycle that falls due finds the replacement, and the
    // command gets TERM without the clock moving again.
    fixture.set_clock(START + 1);
    assert_eq!(term.line(), "term");
    fixture.end_grace(START + 1);
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lost = lines_with(&output, r#"{"event":"lost""#);
    assert_eq!(lost.len(), 1, "{output:?}");
    assert!(
        lost[0].starts_with(r#"{"event":"lost","reason":"superseded","job":"w""#)
            && lost[0].ends_with(r#","command_status":143}"#),
        "{lost:?}"
    );
    assert!(
        lines_with(&output, r#"{"event":"released""#).is_empty(),
        "{output:?}"
    );
    let show = fixture.reference(&["show", "--job", "w"]);
    assert!(
        String::from_utf8_lossy(&show.stdout).contains(r#""holder":"bob""#),
        "{show:?}"
    );
}

#[test]
fn a_store_that_refuses_the_renewal_stops_the_command_and_reports_renewal() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let mut term = fixture.fifo("term");
    let gate = fixture.fifo("gate");
    let script = format!(
        "trap 'echo term > \"{term}\"; read -r _ < \"{gate}\"; exit 143' TERM; \
         echo ready > '{ready}'; while :; do sleep 300 & wait; done",
        term = term.path.display(),
        gate = gate.path.display(),
        ready = ready.path.display()
    );
    let diagnostics = fixture.path("renewal-stderr");
    let running = Fixture::watch(
        fixture
            .with(&renewal_args(true, &["--sem", "gpu", "x.md"], &script))
            .stderr(fs::File::create(&diagnostics).expect("capture wrapper diagnostics")),
        &[&ready, &announced, &term],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    // A ref lock that is not the wrapper's: every publication fails.
    let lock = fixture.path("store").join("refs/locks/state.lock");
    fs::write(&lock, "owned fault fixture").expect("write the lock");
    let admitted = fixture.root();
    fixture.set_clock(START + 1);
    assert_eq!(term.line(), "term");
    let before_exit = fs::read_to_string(&diagnostics).expect("read in-flight diagnostics");
    assert_eq!(fixture.root(), admitted, "a renewal published");
    fs::remove_file(&lock).expect("remove the lock");
    gate.send("go");
    let mut output = running.output();
    output.stderr = fs::read(&diagnostics).expect("read final diagnostics");
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    assert!(
        !before_exit.contains(r#"{"event":"error""#),
        "renewal printed before supervision returned: {before_exit}"
    );
    let lines = stderr_lines(&output);
    assert!(
        lines
            .first()
            .is_some_and(|line| line.starts_with(r#"{"event":"acquired""#)),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with(r#"{"event":"error","reason":"store-write""#),
        "{lines:?}"
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some(r#"{"event":"with-failed","reason":"renewal","job":"w","command_status":143}"#),
        "{lines:?}"
    );
    assert_eq!(
        lines_with(&output, r#"{"event":"released""#).len(),
        2,
        "{lines:?}"
    );
    assert!(
        lines_with(&output, r#"{"event":"lost""#).is_empty(),
        "{lines:?}"
    );
    fixture.assert_empty();
}

/// The first `git` on the inherited `PATH`.
fn real_git() -> PathBuf {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&inherited)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("git on PATH")
}

#[derive(Clone, Copy)]
enum PublicationInterruption {
    IntWithReceipt,
    IntWithoutReceipt,
    BudgetWithoutInt,
}

fn interrupt_during_publication(case: PublicationInterruption) {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["claim", "--job", "seed", "--holder", "seed", "seed.md"]);
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let before = fixture.root();
    let mut committed = fixture.fifo("publication-committed");
    let release = fixture.fifo("publication-receipt-gate");
    let once = fixture.path("first-publication");
    let receipt_path = fixture.path("publication-receipt");
    let launched = fixture.path("launched");
    fs::write(&once, "").expect("arm the shim");
    let shim = fixture.path("shim");
    fs::create_dir(&shim).expect("create the Git shim directory");
    let git = shim.join("git");
    fs::write(
        &git,
        format!(
            "#!/bin/sh\ncase \" $* \" in *' update-ref '*)\n\
             if rm '{once}' 2>/dev/null; then\n\
               '{real_git}' \"$@\" > '{receipt}' || exit $?\n\
               printf '%s\\n' \"$$\" > '{committed}'\n\
               IFS= read -r _ < '{release}'\n\
               exec cat '{receipt}'\n\
             fi;;\nesac\nexec '{real_git}' \"$@\"\n",
            once = once.display(),
            receipt = receipt_path.display(),
            committed = committed.path.display(),
            release = release.path.display(),
            real_git = real_git().display(),
        ),
    )
    .expect("write the Git shim");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&inherited)))
        .expect("join PATH");
    let running = Fixture::watch(
        fixture
            .with(&[
                "--job",
                "w",
                "--holder",
                "h",
                "--sem",
                "gpu",
                "x.md",
                "--",
                "touch",
                launched.to_str().expect("UTF-8 path"),
            ])
            .env("PATH", path),
        &[&committed],
    );
    let shim_pid = committed.line();
    assert!(shim_pid.parse::<u32>().is_ok(), "{shim_pid:?}");
    let during = fixture.root();
    let entries = fixture.store_git(&["ls-tree", "-r", "--name-only", &during]);
    let launched_before_receipt = launched.exists();
    if matches!(
        case,
        PublicationInterruption::IntWithReceipt | PublicationInterruption::IntWithoutReceipt
    ) {
        running.signal("INT");
    }
    match case {
        PublicationInterruption::IntWithReceipt => release.send("deliver"),
        PublicationInterruption::IntWithoutReceipt | PublicationInterruption::BudgetWithoutInt => {
            fixture.set_clock(START + 10);
        }
    }
    let output = running.output();

    assert_ne!(during, before, "the real Git transaction did not commit");
    assert!(entries.lines().any(|entry| entry == "jobs/w"), "{entries}");
    assert!(
        entries.lines().any(|entry| entry == "sem/gpu/slots/w"),
        "{entries}"
    );
    assert!(!launched_before_receipt && !launched.exists(), "{output:?}");
    assert!(!alive(&shim_pid), "the Git shim survived");
    check_interrupted_publication_output(&output, case);

    let after = fixture.root();
    let retained = fixture.store_git(&["ls-tree", "-r", "--name-only", &after]);
    assert!(!retained.lines().any(|entry| entry == "jobs/w"));
    assert!(!retained.lines().any(|entry| entry == "sem/gpu/slots/w"));
    assert_eq!(
        fixture.store_git(&["rev-parse", &format!("{before}:jobs/seed")]),
        fixture.store_git(&["rev-parse", &format!("{after}:jobs/seed")])
    );
    fixture.ok(&["doctor"]);
}

fn check_interrupted_publication_output(output: &Output, case: PublicationInterruption) {
    let status = match case {
        PublicationInterruption::IntWithReceipt | PublicationInterruption::IntWithoutReceipt => 130,
        PublicationInterruption::BudgetWithoutInt => 2,
    };
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(status), "{output:?}");
    let lines = stderr_lines(output);
    let releases = [
        r#"{"event":"released","job":"w","paths":1}"#,
        r#"{"event":"released","semaphore":"gpu","job":"w","live":0,"capacity":1}"#,
    ];
    match case {
        PublicationInterruption::IntWithReceipt => {
            assert_eq!(lines.len(), 4, "{lines:?}");
            assert!(lines[0].starts_with(r#"{"event":"acquired""#), "{lines:?}");
            assert!(lines[1].starts_with(r#"{"event":"claimed""#), "{lines:?}");
            assert_eq!(lines[2..], releases);
        }
        PublicationInterruption::IntWithoutReceipt => assert_eq!(lines, releases),
        PublicationInterruption::BudgetWithoutInt => {
            assert_eq!(lines.len(), 3, "{lines:?}");
            assert!(
                lines[0].starts_with(r#"{"event":"error","reason":"store-write""#)
                    && lines[0].contains("whether it published is unknown"),
                "{lines:?}"
            );
            assert_eq!(lines[1..], releases);
        }
    }
}

#[test]
fn int_during_publication_waits_for_its_receipt_and_releases_the_reservation() {
    interrupt_during_publication(PublicationInterruption::IntWithReceipt);
}

#[test]
fn int_during_publication_releases_its_reservation_when_the_receipt_is_lost() {
    interrupt_during_publication(PublicationInterruption::IntWithoutReceipt);
}

#[test]
fn an_uncertain_admission_releases_its_reservation_and_reports_store_write() {
    interrupt_during_publication(PublicationInterruption::BudgetWithoutInt);
}

/// Announce and block the first selected Git call before it reaches real Git.
fn stalled_git(fixture: &Fixture, git_args: &str) -> (OsString, Fifo, Fifo) {
    let stalled = fixture.fifo("stalled");
    let blocked = fixture.fifo("blocked");
    let once = fixture.path("once");
    fs::write(&once, "").expect("arm the shim");
    let shim = fixture.path("shim");
    fs::create_dir(&shim).expect("create the shim directory");
    let git = shim.join("git");
    fs::write(
        &git,
        format!(
            "#!/bin/sh\ncase \" $* \" in *' {git_args} '*)\n\
             if rm '{once}' 2>/dev/null; then printf '%s\\n' \"$$\" > '{stalled}'; \
             exec cat '{blocked}'; fi;;\nesac\nexec '{real_git}' \"$@\"\n",
            once = once.display(),
            stalled = stalled.path.display(),
            blocked = blocked.path.display(),
            real_git = real_git().display(),
        ),
    )
    .expect("write the Git shim");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&inherited)))
        .expect("join PATH");
    (path, stalled, blocked)
}

/// Advance the fake clock only after the shim announces that Git has started.
fn admission_git_budget(verb: &str, git_args: &str, reason: &str) {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["claim", "--job", "seed", "--holder", "seed", "seed.md"]);
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let root = fixture.root();
    let (path, mut stalled, _blocked) = stalled_git(&fixture, git_args);
    let args = if verb == "with" {
        [
            "--job", "w", "--holder", "h", "x.md", "--", "echo", "launched",
        ]
    } else {
        [
            "acquire", "gpu", "--job", "w", "--holder", "h", "--wait", "0",
        ]
    };
    let mut command = fixture.preview(verb, &args);
    command.env("PATH", path);
    let running = Fixture::watch(&mut command, &[&stalled]);
    let pid = stalled.line();
    assert!(pid.parse::<u32>().is_ok(), "{verb} {git_args}: {pid:?}");
    fixture.set_clock(START + 10);
    eprintln!("{verb}: advanced the clock to the budget while {git_args} stalled");
    let output = running.output();
    let lines = stderr_lines(&output);
    assert_eq!(
        output.status.code(),
        Some(2),
        "{verb} {git_args}: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{verb} {git_args}: {output:?}");
    assert_eq!(lines.len(), 1, "{verb} {git_args}: {lines:?}");
    assert!(
        lines[0].starts_with(&format!(r#"{{"event":"error","reason":"{reason}""#))
            && lines[0].contains("exceeded its 10-second budget"),
        "{verb} {git_args}: {lines:?}"
    );
    assert!(!alive(&pid), "{verb} {git_args}: the Git shim survived");
    assert_eq!(fixture.root(), root, "{verb} {git_args}: the root changed");
}

#[test]
fn an_unreadable_clock_during_uncertain_admission_reports_cleanup_clock_error() {
    for driver in ["Bash", "preview"] {
        let fixture = Fixture::new().with_clock_file();
        fixture.ok(&["claim", "--job", "seed", "--holder", "seed", "seed.md"]);
        let before = fixture.root();
        let launched = fixture.path("launched");
        let args = [
            "--job",
            "w",
            "--holder",
            "h",
            "x.md",
            "--",
            "touch",
            launched.to_str().expect("UTF-8 path"),
        ];
        let mut command = if driver == "Bash" {
            let args: Vec<_> = std::iter::once("with").chain(args).collect();
            fixture.reference_command(&args)
        } else {
            fixture.with(&args)
        };
        let (path, mut stalled, _blocked) = stalled_git(&fixture, "update-ref --no-deref --stdin");
        let running = Fixture::watch(command.env("PATH", path), &[&stalled]);
        let pid = stalled.line();
        assert!(pid.parse::<u32>().is_ok(), "{driver}: {pid:?}");
        fs::remove_file(fixture.clock.as_ref().expect("a clock file")).expect("remove the clock");
        let output = running.output();
        assert_eq!(output.status.code(), Some(125), "{driver}: {output:?}");
        assert!(output.stdout.is_empty(), "{driver}: {output:?}");
        assert!(!launched.exists(), "{driver}: the protected command ran");
        assert!(!alive(&pid), "{driver}: the Git shim survived");
        assert_eq!(fixture.root(), before, "{driver}: the root changed");
        let lines = stderr_lines(&output);
        assert_eq!(lines.len(), 3, "{driver}: {lines:?}");
        assert!(
            lines[0].starts_with(r#"{"event":"error","reason":"store-write""#)
                && lines[0].contains("whether it published is unknown"),
            "{driver}: {lines:?}"
        );
        assert_eq!(
            lines[2],
            r#"{"event":"with-failed","reason":"cleanup","job":"w","command_status":null}"#,
            "{driver}: {lines:?}"
        );
        assert!(
            lines[1].starts_with(r#"{"event":"error","reason":"clock""#)
                && lines[1].contains("GIT_LOCKS_CLOCK must name a readable regular file"),
            "{driver}: {lines:?}"
        );
    }
}

#[test]
fn an_unreadable_initial_test_clock_is_a_usage_error() {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["claim", "--job", "seed", "--holder", "seed", "seed.md"]);
    let before = fixture.root();
    let launched = fixture.path("launched");
    fs::remove_file(fixture.clock.as_ref().expect("a clock file")).expect("remove the clock");
    let output = fixture
        .with(&[
            "--job",
            "w",
            "--holder",
            "h",
            "x.md",
            "--",
            "touch",
            launched.to_str().expect("UTF-8 path"),
        ])
        .output()
        .expect("run with an invalid initial clock");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"error","reason":"usage""#)
            && lines[0].contains("GIT_LOCKS_CLOCK must name a readable regular file"),
        "{lines:?}"
    );
    assert!(!launched.exists(), "the protected command ran");
    assert_eq!(fixture.root(), before, "the root changed");
}

#[test]
fn with_admission_snapshot_is_bounded() {
    admission_git_budget("with", "ls-tree", "store-read");
}

#[test]
fn with_admission_path_hashes_are_bounded() {
    admission_git_budget(
        "with",
        "hash-object --no-filters --stdin-paths",
        "store-read",
    );
}

#[test]
fn with_admission_planner_hash_is_bounded() {
    admission_git_budget("with", "hash-object --stdin", "store-read");
}

#[test]
fn sem_admission_snapshot_is_bounded() {
    admission_git_budget("sem", "ls-tree", "store-read");
}

#[test]
fn sem_admission_planner_hash_is_bounded() {
    admission_git_budget("sem", "hash-object --stdin", "store-read");
}

#[test]
fn with_admission_tree_and_publication_calls_are_bounded() {
    for args in [
        "hash-object -w",
        "read-tree",
        "update-index",
        "write-tree",
        "update-ref",
    ] {
        admission_git_budget("with", args, "store-write");
    }
}

#[test]
fn a_stalled_git_read_in_a_renewal_ends_at_its_budget_and_stops_the_command() {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let mut term = fixture.fifo("term");
    let mut stalled = fixture.fifo("stalled");
    let marker = fixture.path("stall");
    // A `git` on PATH that stalls the first `ls-tree` after the marker
    // appears, and is the real Git otherwise.
    let shim = fixture.path("shim");
    fs::create_dir(&shim).expect("create the shim directory");
    fs::write(
        shim.join("git"),
        format!(
            "#!/bin/sh\ncase \" $* \" in *' ls-tree '*)\n  \
             if rm '{marker}' 2>/dev/null; then echo stalled > '{stalled}'; exec sleep 300; fi;;\n\
             esac\nexec '{git}' \"$@\"\n",
            marker = marker.display(),
            stalled = stalled.path.display(),
            git = real_git().display()
        ),
    )
    .expect("write the git shim");
    fs::set_permissions(shim.join("git"), fs::Permissions::from_mode(0o755)).expect("chmod");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&inherited)))
        .expect("join PATH");
    let script = format!(
        "trap 'echo term > \"{term}\"; exit 143' TERM; echo ready > '{ready}'; \
         while :; do sleep 300 & wait; done",
        term = term.path.display(),
        ready = ready.path.display()
    );
    // TTL 33: a cycle falls due every 11 seconds and must end within 32, so
    // the 10-second budget, not the cycle deadline, ends the stalled read.
    let mut command = fixture.with(&[
        "--renew", "--ttl", "33", "--job", "w", "--holder", "alice", "x.md", "--", "sh", "-c",
        &script,
    ]);
    command.env("PATH", path);
    let running = Fixture::watch(&mut command, &[&ready, &announced, &term, &stalled]);
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 11).to_string());
    fs::write(&marker, "").expect("write the marker");
    let admitted = fixture.root();
    fixture.set_clock(START + 11);
    assert_eq!(stalled.line(), "stalled");
    fixture.set_clock(START + 21);
    assert_eq!(term.line(), "term");
    fixture.end_grace(START + 21);
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"claimed","job":"w""#),
        "{lines:?}"
    );
    assert!(
        lines[1].starts_with(r#"{"event":"error","reason":"store-read""#)
            && lines[1].contains("exceeded its 10-second budget"),
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with(r#"{"event":"released","job":"w""#),
        "{lines:?}"
    );
    assert_eq!(
        lines[3],
        r#"{"event":"with-failed","reason":"renewal","job":"w","command_status":143}"#
    );
    assert_ne!(fixture.root(), admitted);
    fixture.assert_empty();
}

#[test]
fn after_kill_9_of_the_wrapper_the_root_stays_for_two_intervals() {
    use std::os::unix::process::ExitStatusExt as _;

    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let responses = fixture.fifo("observed");
    // Keep the command alive independently of the wrapper's output pipes.
    // Each request reports the clock and authoritative root it actually read.
    let script = r#"
        exec >/dev/null 2>&1
        exec 3<"$OBSERVE_GATE" 4>"$OBSERVE_RESPONSES"
        echo ready > "$OBSERVE_READY"
        while IFS= read -r request <&3; do
            now=$(cat "$OBSERVE_CLOCK") || exit 1
            root=$(git --git-dir="$OBSERVE_STORE" rev-parse refs/locks/state) || exit 1
            printf '%s %s\n' "$now" "$root" >&4 || exit 1
        done
    "#;
    let mut wrapper = fixture.with(&renewal_args(true, &["x.md"], script));
    wrapper
        .env("OBSERVE_GATE", &gate.path)
        .env("OBSERVE_RESPONSES", &responses.path)
        .env("OBSERVE_READY", &ready.path)
        .env("OBSERVE_CLOCK", fixture.path("clock"))
        .env("OBSERVE_STORE", fixture.path("store"));
    let running = Fixture::watch(&mut wrapper, &[&ready, &announced]);
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    let mut replies = BufReader::new(File::open(&responses.path).expect("open responses"));
    // Only the command now owns a response writer: its exit gives us EOF.
    drop(responses);
    let mut observe = |at: u64| {
        gate.send("observe");
        let mut reply = String::new();
        replies.read_line(&mut reply).expect("read observation");
        let (observed_at, root) = reply.trim_end().split_once(' ').expect("clock and root");
        assert_eq!(
            observed_at,
            at.to_string(),
            "command observed a stale clock"
        );
        root.to_owned()
    };
    let admitted = observe(START);
    fixture.set_clock(START + 1);
    assert_eq!(announced.line(), (START + 2).to_string());
    let renewed = observe(START + 1);
    assert_ne!(
        renewed, admitted,
        "live renewal must change the observed root"
    );

    running.signal("KILL");
    let output = running.output();
    assert_eq!(output.status.signal(), Some(libc::SIGKILL), "{output:?}");
    for at in [START + 2, START + 3] {
        fixture.set_clock(at);
        assert_eq!(observe(at), renewed, "renewal after wrapper exit");
    }
    drop(gate);
    assert_eq!(
        replies.read_line(&mut String::new()).expect("command EOF"),
        0
    );
}

#[test]
fn a_late_renewal_cycle_stops_the_child_while_its_lease_is_live() {
    let fixture = Fixture::new().with_clock_file();
    // A completed renewal announces its next due reading here. Have the
    // child report TERM on the same FIFO so either outcome wakes the test.
    let mut event = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let hold = fixture.fifo("hold");
    let cleanup = fixture.fifo("cleanup");
    let script = format!(
        "trap 'echo term > \"{event}\"; read -r _ < \"{cleanup}\"; exit 143' TERM; \
         echo ready > '{ready}'; read -r _ < '{hold}'",
        event = event.path.display(),
        cleanup = cleanup.path.display(),
        ready = ready.path.display(),
        hold = hold.path.display(),
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["x.md"], &script)),
        &[&ready, &event],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(event.line(), (START + 1).to_string());
    let admitted = fixture.root();
    let expiry = fixture.expires(&admitted, "jobs/w");
    assert_eq!(expiry, START + 3);

    // Moving back preserves monotonic time. Wait for the revised due
    // reading before advancing three seconds past the original reference.
    fixture.set_clock(START - 2);
    assert_eq!(event.line(), (START - 1).to_string());
    let now = START + 1;
    assert!(now < expiry);
    fixture.set_clock(now);
    assert_eq!(
        event.line(),
        "term",
        "the live lease passed its cycle deadline"
    );
    assert_eq!(
        fixture.root(),
        admitted,
        "renewal changed the admitted root"
    );
    cleanup.send("go");

    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"claimed","job":"w""#),
        "{lines:?}"
    );
    assert_eq!(lines[1], r#"{"event":"released","job":"w","paths":1}"#);
    assert_eq!(
        lines[2],
        r#"{"event":"with-failed","reason":"renewal","job":"w","command_status":143}"#
    );
    assert_ne!(fixture.root(), admitted);
    fixture.assert_empty();
}

#[test]
fn a_wall_clock_step_back_keeps_renewal_running_and_shortens_nothing() {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let script = format!(
        "echo ready > '{}'; read -r _ < '{}'",
        ready.path.display(),
        gate.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["x.md"], &script)),
        &[&ready, &announced],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    fixture.set_clock(START + 1);
    assert_eq!(announced.line(), (START + 2).to_string());
    let renewed = fixture.root();
    assert_eq!(fixture.expires(&renewed, "jobs/w"), START + 4);
    // An hour back: the wrapper reads it and still waits one second for its
    // next cycle, which runs and keeps the later expiry.
    let back = START + 1 - 3_600;
    fixture.set_clock(back);
    assert_eq!(announced.line(), (back + 1).to_string());
    fixture.set_clock(back + 1);
    assert_eq!(announced.line(), (back + 2).to_string());
    assert_eq!(fixture.root(), renewed, "a renewal shortened the lease");
    gate.send("go");
    let output = running.output();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        lines_with(&output, r#"{"event":"lost""#).is_empty(),
        "{output:?}"
    );
    assert_eq!(
        lines_with(&output, r#"{"event":"released""#),
        [r#"{"event":"released","job":"w","paths":1}"#]
    );
    fixture.assert_empty();
}

#[test]
fn a_command_that_exits_during_a_renewal_leaves_nothing_after_cleanup() {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    // The publication gate announces each pause on `<gate>.ready`.
    let commit_gate = fixture.path("commit-gate");
    let mut paused = fixture.fifo("commit-gate.ready");
    let script = format!(
        "echo ready > '{ready}'; read -r _ < '{gate}'; echo bye > '{ready}'",
        ready = ready.path.display(),
        gate = gate.path.display()
    );
    let running = Fixture::watch(
        fixture
            .with(&renewal_args(true, &["x.md"], &script))
            .env("GIT_LOCKS_PAUSE_BEFORE_COMMIT", &commit_gate),
        &[&ready, &announced, &paused],
    );
    // Admission's publication passes the gate; renewal's will wait at it.
    assert_eq!(paused.line(), "ready");
    fs::write(&commit_gate, "").expect("open the gate");
    assert_eq!(ready.line(), "ready");
    fs::remove_file(&commit_gate).expect("close the gate");
    assert_eq!(announced.line(), (START + 1).to_string());
    let admitted = fixture.root();
    fixture.set_clock(START + 1);
    assert_eq!(
        paused.line(),
        "ready",
        "the renewal did not reach its publication"
    );
    gate.send("go");
    assert_eq!(ready.line(), "bye");
    fs::write(&commit_gate, "").expect("open the gate");
    let output = running.output();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        lines_with(&output, r#"{"event":"lost""#).is_empty(),
        "{output:?}"
    );
    assert_eq!(
        lines_with(&output, r#"{"event":"released""#),
        [r#"{"event":"released","job":"w","paths":1}"#]
    );
    assert_ne!(fixture.root(), admitted);
    fixture.assert_empty();
}

/// A renewal cycle planned while every member was live, held at its
/// publication gate until the clock reaches the members' expiry
/// (git-stunts/locks#305). TTL 3 is under the 11 seconds
/// git-stunts/locks#294 names. With `competitor`, bob takes `x.md` and the
/// only `gpu` slot while the cycle waits. Renewal extends a continuously
/// valid acquisition and cannot resurrect a dead one: the cycle publishes
/// nothing, and the wrapper reports the members lost.
fn late_renewal(competitor: bool) {
    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let mut term = fixture.fifo("term");
    let gate = fixture.fifo("gate");
    let commit_gate = fixture.path("commit-gate");
    let mut paused = fixture.fifo("commit-gate.ready");
    let script = format!(
        "trap 'echo term > \"{term}\"; read -r _ < \"{gate}\"; exit 143' TERM; \
         echo ready > '{ready}'; while :; do sleep 300 & wait; done",
        term = term.path.display(),
        gate = gate.path.display(),
        ready = ready.path.display()
    );
    let running = Fixture::watch(
        fixture
            .with(&renewal_args(true, &["--sem", "gpu", "x.md"], &script))
            .env("GIT_LOCKS_PAUSE_BEFORE_COMMIT", &commit_gate),
        &[&ready, &announced, &term, &paused],
    );
    // Admission's publication passes the gate; the renewal's waits at it.
    assert_eq!(paused.line(), "ready");
    fs::write(&commit_gate, "").expect("open the gate");
    assert_eq!(ready.line(), "ready");
    fs::remove_file(&commit_gate).expect("close the gate");
    assert_eq!(announced.line(), (START + 1).to_string());
    let admitted = fixture.root();
    assert_eq!(fixture.expires(&admitted, "jobs/w"), START + 3);
    fixture.set_clock(START + 1);
    assert_eq!(
        paused.line(),
        "ready",
        "the renewal did not reach its publication"
    );
    // The cycle planned at START + 1. Its members expire at START + 3
    // (equality is expired) while it waits.
    fixture.set_clock(START + 3);
    if competitor {
        fixture.ok(&["claim", "--job", "b", "--holder", "bob", "x.md"]);
        fixture.ok(&["sem", "acquire", "gpu", "--job", "b", "--holder", "bob"]);
    }
    let before = fixture.root();
    fs::write(&commit_gate, "").expect("open the gate");
    assert_eq!(term.line(), "term");
    // The command still runs and nothing has been cleaned up yet: whatever
    // the store shows now is what the late cycle left.
    let after = fixture.root();
    assert!(
        after == before,
        "the late renewal published over an expired lease at {}: jobs/w now expires at {}",
        START + 3,
        fixture.expires(&after, "jobs/w")
    );
    let check = fixture.reference(&["check", "x.md"]);
    let gpu = fixture.reference(&["sem", "show", "gpu"]);
    if competitor {
        assert!(
            String::from_utf8_lossy(&check.stdout)
                .starts_with(r#"{"path":"x.md","state":"held","holder":"bob","job":"b""#),
            "{check:?}"
        );
        assert!(
            String::from_utf8_lossy(&gpu.stdout).contains(r#""live":1"#),
            "{gpu:?}"
        );
    } else {
        assert!(
            String::from_utf8_lossy(&check.stdout).contains(r#""state":"expired""#),
            "{check:?}"
        );
        assert!(
            String::from_utf8_lossy(&gpu.stdout).contains(r#""live":0"#),
            "{gpu:?}"
        );
    }
    gate.send("go");
    fixture.end_grace(START + 3);
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    assert!(
        lines_with(&output, r#"{"event":"with-failed""#).is_empty(),
        "{output:?}"
    );
    let reason = if competitor { "missing" } else { "expired" };
    let lost = lines_with(&output, r#"{"event":"lost""#);
    assert_eq!(lost.len(), 2, "{output:?}");
    assert!(
        lost.iter().all(|line| line.starts_with(&format!(
            r#"{{"event":"lost","reason":"{reason}","job":"w""#
        )) && line.contains(r#","command_status":143"#)),
        "{lost:?}"
    );
    assert!(
        lost.iter()
            .any(|line| line.ends_with(r#","semaphore":"gpu"}"#)),
        "{lost:?}"
    );
    if competitor {
        assert_eq!(fixture.root(), before, "cleanup touched bob's acquisition");
    } else {
        fixture.assert_empty();
    }
}

#[test]
fn a_renewal_that_publishes_after_expiry_publishes_nothing_and_is_lost() {
    late_renewal(false);
}

#[test]
fn a_late_renewal_never_overwrites_an_acquisition_made_after_expiry() {
    late_renewal(true);
}

#[test]
fn term_during_renewal_publication_reaches_the_command_and_preserves_cancellation() {
    let fixture = Fixture::new().with_clock_file();
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("command-ready");
    let block = fixture.fifo("command-block");
    let observed = fixture.path("command-signal");
    let commit_gate = fixture.path("commit-gate");
    let mut paused = fixture.fifo("commit-gate.ready");
    let script = format!(
        "trap 'echo TERM > \"{observed}\"; exit 42' TERM; \
         exec 3<>'{block}'; echo ready > '{ready}'; read -r line <&3",
        observed = observed.display(),
        block = block.path.display(),
        ready = ready.path.display()
    );
    let running = Fixture::watch(
        fixture
            .with(&renewal_args(true, &["x.md"], &script))
            .env("GIT_LOCKS_PAUSE_BEFORE_COMMIT", &commit_gate),
        &[&ready, &announced, &paused],
    );
    assert_eq!(paused.line(), "ready", "await admission publication");
    fs::write(&commit_gate, "").expect("permit admission");
    assert_eq!(ready.line(), "ready");
    fs::remove_file(&commit_gate).expect("hold renewal publication");
    assert_eq!(announced.line(), (START + 1).to_string());
    fixture.set_clock(START + 1);
    assert_eq!(paused.line(), "ready", "await renewal publication");

    running.signal("TERM");
    fs::write(&commit_gate, "").expect("permit the in-flight renewal to finish");
    let output = running.output();
    assert_eq!(
        fs::read_to_string(observed).expect("child observed TERM"),
        "TERM\n"
    );
    assert_eq!(output.status.code(), Some(143), "{output:?}");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"claimed","job":"w""#),
        "{lines:?}"
    );
    assert_eq!(lines[1], r#"{"event":"released","job":"w","paths":1}"#);
    fixture.assert_empty();
}

#[test]
fn renew_needs_a_ttl_of_three_seconds() {
    let fixture = Fixture::new();
    let output = fixture
        .with(&[
            "--renew", "--ttl", "2", "--job", "w", "--holder", "h", "x.md", "--", "true",
        ])
        .output()
        .expect("run with");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let lines = stderr_lines(&output);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with(r#"{"event":"error","reason":"usage""#) && lines[0].contains("--ttl"),
        "{lines:?}"
    );
    assert!(
        !fixture.path("store").exists(),
        "the refusal touched the store"
    );
}

#[test]
fn a_setup_failure_while_the_launch_gate_is_closed_restores_the_terminal() {
    let fixture = Fixture::new();
    let gate = fixture.fifo("launch");
    let gated = gated(&fixture, &gate);
    let child = gated.child_owns_the_terminal();
    gate.send("fail");
    let lines = gated.finish(&fixture, "status=125", &child);
    assert!(lines.iter().any(|line| line == LAUNCH_FAILED), "{lines:?}");
}

#[test]
fn a_ctrl_z_after_the_handoff_and_before_exec_does_not_stop_the_launch() {
    // Review F-2 on git-stunts/locks#266. Once the launching child holds the
    // terminal, a Ctrl-Z goes to its group alone. Stopped before `exec`, it
    // would leave the wrapper blocked in `spawn()` and the caller's shell
    // waiting on a job that never stops: the session would hang. The child
    // ignores the stop until `exec`, so the command runs once the gate opens.
    // A regression hangs here rather than failing; the job's limit ends it.
    let fixture = Fixture::new();
    let gate = fixture.fifo("launch");
    let gated = gated(&fixture, &gate);
    let child = gated.child_owns_the_terminal();
    let sent = Command::new("kill")
        .args(["-TSTP", "--", &format!("-{child}")])
        .status()
        .expect("run kill");
    assert!(sent.success());
    gate.send("g");
    let output = gated.running.output();
    drop(gated.ready);
    let lines = terminal_lines(&output);
    assert_eq!(
        after(&lines, "status=0"),
        Some("foreground"),
        "the terminal was not restored: {lines:?}"
    );
    assert!(gated.marker.exists(), "the command never ran: {lines:?}");
    assert!(
        !lines.iter().any(|line| line.contains("with-failed")),
        "{lines:?}"
    );
    fixture.assert_empty();
}

#[test]
fn an_abandoned_launch_handshake_fails_closed() {
    // The test's handle is the gate's only writer. Dropping it is end of
    // file for the waiting child, which fails the launch instead of waiting
    // for ever: a stuck handshake ends on an event, never on a clock.
    let fixture = Fixture::new();
    let gate = fixture.fifo("launch");
    let gated = gated(&fixture, &gate);
    let child = gated.child_owns_the_terminal();
    drop(gate);
    let lines = gated.finish(&fixture, "status=125", &child);
    assert!(lines.iter().any(|line| line == LAUNCH_FAILED), "{lines:?}");
}

/// The disposable store must be removable even if a read-only assertion unwinds.
struct ReadOnlyStore(PathBuf);

impl ReadOnlyStore {
    fn new(store: PathBuf) -> Self {
        let guard = Self(store);
        let status = guard.chmod("a-w").expect("protect the disposable store");
        assert!(status.success(), "chmod a-w: {status}");
        guard
    }

    fn chmod(&self, mode: &str) -> io::Result<std::process::ExitStatus> {
        Command::new("chmod")
            .args(["-R", mode])
            .arg(&self.0)
            .status()
    }
}

impl Drop for ReadOnlyStore {
    fn drop(&mut self) {
        let result = self.chmod("u+w");
        if !result.as_ref().is_ok_and(std::process::ExitStatus::success) {
            if std::thread::panicking() {
                eprintln!("restoring disposable store permissions failed: {result:?}");
            } else {
                panic!("restoring disposable store permissions failed: {result:?}");
            }
        }
    }
}

#[test]
fn a_read_only_store_stops_supervised_renewal() {
    let name = "a_read_only_store_stops_supervised_renewal";
    let marker = "verified non-root read-only store";
    let account = |args: &[&str]| -> u32 {
        let result = Command::new("id").args(args).output().expect("run id");
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    if account(&["-u"]) == 0 {
        let uid = account(&["-u", "nobody"]);
        assert_ne!(uid, 0);
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", name, "--nocapture"])
            .gid(account(&["-g", "nobody"]))
            .uid(uid)
            .output()
            .expect("run the fixture as nobody");
        assert!(output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(marker),
            "{output:?}"
        );
        return;
    }

    let fixture = Fixture::new().with_clock_file();
    fixture.ok(&["sem", "create", "gpu", "--capacity", "1"]);
    let mut announced = fixture.fifo("clock.ready");
    let mut ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let hold = fixture.fifo("hold");
    let script = format!(
        "trap 'echo term > \"{term}\"; read -r _ < \"{gate}\"; exit 143' TERM; \
         echo ready > '{ready}'; read -r _ < '{hold}'",
        hold = hold.path.display(),
        term = announced.path.display(),
        gate = gate.path.display(),
        ready = ready.path.display()
    );
    let running = Fixture::watch(
        &mut fixture.with(&renewal_args(true, &["--sem", "gpu", "x.md"], &script)),
        &[&ready, &announced],
    );
    assert_eq!(ready.line(), "ready");
    assert_eq!(announced.line(), (START + 1).to_string());
    let probe = fixture.path("store/objects/renewal-write-probe");
    fs::write(&probe, b"").expect("writable before the fault");
    fs::remove_file(&probe).expect("remove probe");
    let read_only = ReadOnlyStore::new(fixture.path("store"));
    let denied = fs::write(&probe, b"").expect_err("read-only store must reject a write");
    assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);

    let admitted = fixture.root();
    fixture.set_clock(START + 1);
    // A successful renewal announces its next cycle on this same FIFO.
    let event = announced.line();
    let after = fixture.root();
    drop(read_only);
    assert_eq!(event, "term");
    assert_eq!(after, admitted, "a renewal published");
    gate.send("go");
    let output = running.output();
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lines = stderr_lines(&output);
    let events: Vec<_> = lines
        .iter()
        .map(|line| line.split(',').next().unwrap_or(""))
        .collect();
    assert_eq!(
        events,
        [
            r#"{"event":"acquired""#,
            r#"{"event":"claimed""#,
            r#"{"event":"error""#,
            r#"{"event":"released""#,
            r#"{"event":"released""#,
            r#"{"event":"with-failed""#
        ],
        "{lines:?}"
    );
    assert!(
        lines[2].starts_with(r#"{"event":"error","reason":"store-write""#),
        "{lines:?}"
    );
    assert_eq!(
        lines[5],
        r#"{"event":"with-failed","reason":"renewal","job":"w","command_status":143}"#
    );
    fixture.assert_empty();
    eprintln!("{marker}");
}
