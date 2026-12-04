//! `git-locks-preview with` without a terminal (git-stunts/locks#265): the
//! preview admits, launches, supervises and cleans up; `bin/git-locks`
//! creates the fixtures and observes the store. Every wait is an event: a
//! FIFO the command or a test gate opens, or process exit. Lease time is
//! `GIT_LOCKS_NOW`, or a `GIT_LOCKS_CLOCK` file the test moves; no test
//! sleeps or measures time.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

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

    /// A FIFO under the fixture.
    fn fifo(&self, name: &str) -> PathBuf {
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

    /// Nothing is held: no path reservation and no live slot of `gpu`.
    fn assert_empty(&self) {
        let list = self.reference(&["list"]);
        assert!(list.status.success() && list.stdout.is_empty(), "{list:?}");
        if self.path("store").join("refs/locks/state").exists() {
            let gpu = self.reference(&["sem", "show", "gpu"]);
            if gpu.status.success() {
                assert!(
                    String::from_utf8_lossy(&gpu.stdout).contains("\"live\":0"),
                    "{gpu:?}"
                );
            }
        }
    }
}

/// The lines a FIFO receives from one writer, read to its end.
fn read_fifo(path: &Path) -> String {
    fs::read_to_string(path).expect("read the FIFO")
}

/// Open the FIFO for writing and write one line: releases a reader.
fn release_fifo(path: &Path) {
    let mut gate = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open the gate");
    gate.write_all(b"go\n").expect("write the gate");
}

/// Send `signal` (a `kill` name) to `child`.
fn send(child: &Child, signal: &str) {
    let sent = Command::new("kill")
        .arg(format!("-{signal}"))
        .arg(child.id().to_string())
        .status()
        .expect("run kill");
    assert!(sent.success());
}

fn stderr_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Whether process `pid` still runs (a zombie has stopped running).
fn running(pid: &str) -> bool {
    let stat = PathBuf::from(format!("/proc/{pid}/stat"));
    if Path::new("/proc/self/stat").exists() {
        return fs::read_to_string(stat).is_ok_and(|text| {
            text.rsplit_once(')')
                .is_some_and(|(_, rest)| rest.split_whitespace().next() != Some("Z"))
        });
    }
    Command::new("kill")
        .args(["-0", pid])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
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
    assert!(
        fixture
            .reference(&["sem", "create", "gpu", "--capacity", "1"])
            .status
            .success()
    );
    assert!(
        fixture
            .reference(&["sem", "acquire", "gpu", "--job", "other", "--holder", "o"])
            .status
            .success()
    );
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
    let path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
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

/// The command reports `ready` on one FIFO and waits on another; returns the
/// running wrapper and the gate.
fn held(fixture: &Fixture, claims: &[&str]) -> (Child, PathBuf) {
    let ready = fixture.fifo("ready");
    let gate = fixture.fifo("gate");
    let script = format!(
        "echo ready > '{}'; read -r _ < '{}'",
        ready.display(),
        gate.display()
    );
    let mut args = vec!["--job", "w", "--holder", "alice"];
    args.extend_from_slice(claims);
    args.extend_from_slice(&["--", "sh", "-c", &script]);
    let child = fixture.with(&args).spawn().expect("spawn with");
    assert_eq!(read_fifo(&ready), "ready\n");
    (child, gate)
}

#[test]
fn an_administrative_release_is_lost_and_a_replacement_survives() {
    for replace in [false, true] {
        let fixture = Fixture::new();
        let (child, gate) = held(&fixture, &["x.md"]);
        assert!(
            fixture
                .reference(&["release", "--job", "w"])
                .status
                .success()
        );
        if replace {
            assert!(
                fixture
                    .reference(&["claim", "--job", "w", "--holder", "bob", "x.md"])
                    .status
                    .success()
            );
        }
        release_fifo(&gate);
        let output = child.wait_with_output().expect("wait for with");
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
    assert!(
        fixture
            .reference(&["sem", "create", "gpu", "--capacity", "1"])
            .status
            .success()
    );
    let (child, gate) = held(&fixture, &["--sem", "gpu", "x.md"]);
    let lock = fixture.path("store").join("refs/locks/state.lock");
    fs::write(&lock, "owned fault fixture").expect("write the lock");
    release_fifo(&gate);
    let output = child.wait_with_output().expect("wait for with");
    assert_eq!(output.status.code(), Some(125), "{output:?}");
    let lines = stderr_lines(&output);
    assert!(
        lines
            .iter()
            .any(|line| line.contains(r#""reason":"store-write""#)),
        "{lines:?}"
    );
    assert!(
        lines.contains(
            &r#"{"event":"with-failed","reason":"cleanup","job":"w","command_status":0}"#
                .to_owned()
        ),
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
        !running(pid.trim()),
        "the background descendant outlived with"
    );
    fixture.assert_empty();
}

#[test]
fn int_during_the_command_ends_with_130_after_cleanup() {
    let fixture = Fixture::new();
    assert!(
        fixture
            .reference(&["sem", "create", "gpu", "--capacity", "1"])
            .status
            .success()
    );
    let ready = fixture.fifo("ready");
    let marker = fixture.path("interrupted");
    let script = format!(
        "trap 'touch \"{}\"; exit 130' INT; sleep 300 & echo ready > '{}'; wait",
        marker.display(),
        ready.display()
    );
    let child = fixture
        .with(&[
            "--job", "w", "--holder", "h", "--sem", "gpu", "x.md", "--", "sh", "-c", &script,
        ])
        .spawn()
        .expect("spawn with");
    assert_eq!(read_fifo(&ready), "ready\n");
    send(&child, "INT");
    let output = child.wait_with_output().expect("wait for with");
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
    let ready = fixture.fifo("ready");
    let stopping = fixture.fifo("stopping");
    let pidfile = fixture.path("pid");
    // TERM is ignored, by the shell and the sleeps it starts. The supervisor
    // sends CONT only after its grace has started, so the CONT trap is the
    // event that lets the test move the clock past the grace.
    let script = format!(
        "trap '' TERM; trap 'echo cont > \"{stopping}\"' CONT; echo $$ > '{pid}'; \
         echo ready > '{ready}'; while :; do sleep 300 & wait; done",
        stopping = stopping.display(),
        pid = pidfile.display(),
        ready = ready.display()
    );
    let child = fixture
        .with(&[
            "--job", "w", "--holder", "h", "x.md", "--", "sh", "-c", &script,
        ])
        .spawn()
        .expect("spawn with");
    assert_eq!(read_fifo(&ready), "ready\n");
    send(&child, "TERM");
    let mut line = String::new();
    BufReader::new(fs::File::open(&stopping).expect("open the CONT FIFO"))
        .read_line(&mut line)
        .expect("read the CONT line");
    assert_eq!(line, "cont\n");
    // Keep the FIFO open so a later trap never blocks, then pass the grace.
    let _keep = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&stopping)
        .expect("hold the CONT FIFO");
    fs::write(fixture.clock.as_ref().expect("clock"), "1000002").expect("move the clock");
    let output = child.wait_with_output().expect("wait for with");
    assert_eq!(output.status.code(), Some(143), "{output:?}");
    let pid = fs::read_to_string(&pidfile).expect("read the pid");
    assert!(!running(pid.trim()), "the TERM-resistant command survived");
    fixture.assert_empty();
}

#[test]
fn a_signal_pending_after_admission_prevents_launch() {
    let fixture = Fixture::new();
    let gate = fixture.path("read-gate");
    let ready = fixture.fifo("read-gate.ready");
    let marker = fixture.path("marker");
    let child = fixture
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
        .env("GIT_LOCKS_PAUSE_AFTER_READ", &gate)
        .spawn()
        .expect("spawn with");
    // The admission's read gate: every later read gate is drained unseen.
    let first = fs::File::open(&ready).expect("open the ready FIFO");
    let mut line = String::new();
    BufReader::new(first)
        .read_line(&mut line)
        .expect("read the ready line");
    assert_eq!(line, "ready\n");
    let drain = ready.clone();
    std::thread::spawn(move || {
        while let Ok(text) = fs::read_to_string(&drain) {
            let _ = text;
        }
    });
    send(&child, "INT");
    fs::write(&gate, "").expect("open the read gate");
    let output = child.wait_with_output().expect("wait for with");
    assert_eq!(output.status.code(), Some(130), "{output:?}");
    assert!(!marker.exists(), "a pending signal did not prevent launch");
    fixture.assert_empty();
}

#[test]
fn the_command_gets_the_default_signal_mask_and_dispositions() {
    if !Path::new("/proc/self/status").exists() {
        // The fields below are Linux's; the Docker worker runs Linux.
        panic!("this check needs /proc/self/status");
    }
    let fields = |status: &[u8]| -> Vec<String> {
        String::from_utf8_lossy(status)
            .lines()
            .filter(|line| {
                ["SigBlk:", "SigIgn:", "SigCgt:"]
                    .iter()
                    .any(|key| line.starts_with(key))
            })
            .map(str::to_owned)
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
fn a_terminal_attached_invocation_is_refused_before_admission() {
    // `script` gives the wrapper a new session whose controlling terminal
    // is stdin, stdout and stderr, in the foreground.
    let fixture = Fixture::new();
    let marker = fixture.path("marker");
    let line = format!(
        "'{PREVIEW}' with --job w --holder h x.md -- touch '{}'; echo \"status=$?\"",
        marker.display()
    );
    let output = Command::new("script")
        .args(["-q", "-e", "-c", &line, "/dev/null"])
        .env_clear()
        .envs(fixture.environment())
        .current_dir(&fixture.root)
        .stdin(Stdio::null())
        .output()
        .expect("run script (util-linux), which this check needs");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("status=2"), "{output:?}");
    assert!(text.contains("git-stunts/locks#266"), "{output:?}");
    assert!(!marker.exists(), "a terminal-attached command ran");
    assert!(
        !fixture.path("store").exists(),
        "the refusal touched the store"
    );
}
