//! `git-locks-preview with` (git-stunts/locks#265, and #266 on a terminal): the
//! preview admits, launches, supervises and cleans up; `bin/git-locks`
//! creates the fixtures and observes the store. Every wait is an event: a
//! line on a FIFO the test holds open, or process exit. When the wrapper
//! exits, a watcher writes `exited` to every FIFO the test waits on, so a
//! missing event fails the check instead of hanging it. Lease time is
//! `GIT_LOCKS_NOW`, or a `GIT_LOCKS_CLOCK` file the test moves; no test
//! sleeps or measures time. Linux only, as the guarded runner is.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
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
    watcher: JoinHandle<Output>,
}

impl Running {
    /// Send `signal` (a `kill` name) to the wrapper.
    fn signal(&self, signal: &str) {
        let sent = Command::new("kill")
            .arg(format!("-{signal}"))
            .arg(self.pid.to_string())
            .status()
            .expect("run kill");
        assert!(sent.success());
    }

    fn output(self) -> Output {
        self.watcher.join().expect("the watcher")
    }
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
        let path = self.path(name);
        let made = Command::new("mkfifo").arg(&path).status().expect("mkfifo");
        assert!(made.success());
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("hold the FIFO");
        Fifo {
            path,
            lines: BufReader::new(file),
        }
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
        Command::new("bash")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"))
            .args(args)
            .env_clear()
            .envs(self.environment())
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .output()
            .expect("run bin/git-locks")
    }

    fn ok(&self, args: &[&str]) {
        let output = self.reference(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// The preview's `with ARGS`, unstarted, every stream piped.
    fn with(&self, args: &[&str]) -> Command {
        let mut command = Command::new(PREVIEW);
        command
            .arg("with")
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
        let pid = child.id();
        let paths: Vec<PathBuf> = fifos.iter().map(|fifo| fifo.path.clone()).collect();
        let watcher = std::thread::spawn(move || {
            let output = child.wait_with_output().expect("wait for with");
            for path in paths {
                if let Ok(mut writer) = fs::OpenOptions::new().write(true).open(path) {
                    let _ = writeln!(writer, "exited");
                }
            }
            output
        });
        Running { pid, watcher }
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

/// A `/proc/<pid>/status` signal-set line with only the standard signals
/// 1 to 31 kept. The real-time signals above them include glibc's internal
/// SIGCANCEL and SIGSETXID, which glibc's `posix_spawn` sets to ignored in
/// the child while a fork and `exec` (the launch with a `pre_exec` gate,
/// git-stunts/locks#266) leaves them at their default; neither is part of
/// what a caller or the command can set or observe through the shell.
fn standard_signals(line: &str) -> String {
    let (key, mask) = line.split_once('\t').unwrap_or((line, "0"));
    let mask = u64::from_str_radix(mask.trim(), 16).expect("a hexadecimal mask");
    format!("{key}\t{:016x}", mask & 0x7fff_ffff)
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
    // the working directory, and a missing interpreter is 126, not 127.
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
        ("bad-interpreter", 126),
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
    let pid = child.id();
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(input).expect("type on the terminal");
    let paths: Vec<PathBuf> = fifos.iter().map(|fifo| fifo.path.clone()).collect();
    let watcher = std::thread::spawn(move || {
        // The terminal's input stays open until the session ends.
        let output = child.wait_with_output().expect("wait for script");
        drop(stdin);
        for path in paths {
            if let Ok(mut writer) = fs::OpenOptions::new().write(true).open(path) {
                let _ = writeln!(writer, "exited");
            }
        }
        output
    });
    Running { pid, watcher }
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
