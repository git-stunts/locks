//! Publishes into real stores in both hash formats. The symbolic-ref case
//! mirrors `test/root-refs.py`; the busy-lock and read-only cases mirror the
//! store errors of `docs/store-errors.md` and `test/output-contract.py`.
//! Time is a fake clock: no test sleeps or measures real elapsed time.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use git_locks_core::{
    Backend, Backoff, Clock, Edit, GIT_BUDGET, GitCli, Migration, Publication, Random, RetryPolicy,
    STATE_REF, SplitMix64, Store, WriteError,
};

const FORMATS: [&str; 2] = ["sha1", "sha256"];

/// The parent environment without any `GIT_*` variable.
fn clean_environment() -> Vec<(OsString, OsString)> {
    std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_"))
        .collect()
}

/// A private directory removed when the fixture is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("git-locks-publish-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create {}: {error}", path.display()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A read-only case may leave directories without write permission.
        restore_writable(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn restore_writable(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_dir()
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
        if let Ok(children) = fs::read_dir(path) {
            for child in children.flatten() {
                restore_writable(&child.path());
            }
        }
    }
}

/// One bare store and a private `TMPDIR` for the backend's indexes.
struct Fixture {
    scratch: Scratch,
    store: PathBuf,
    format: &'static str,
}

impl Fixture {
    fn new(format: &'static str) -> Self {
        let scratch = Scratch::new();
        let store = scratch.0.join("store.git");
        fs::create_dir(scratch.0.join("tmp")).expect("tmp");
        let fixture = Self {
            scratch,
            store,
            format,
        };
        let output = Self::command(&fixture.scratch.0)
            .args([
                "init",
                "-q",
                "--bare",
                &format!("--object-format={format}"),
                "store.git",
            ])
            .output()
            .expect("git init");
        checked(output, "git init");
        fixture
    }

    fn command(cwd: &Path) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(clean_environment())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(cwd);
        command
    }

    fn base(&self) -> &Path {
        &self.scratch.0
    }

    fn temp(&self) -> PathBuf {
        self.base().join("tmp")
    }

    fn width(&self) -> usize {
        if self.format == "sha1" { 40 } else { 64 }
    }

    /// Plain Git on the store, for fixtures and as the oracle.
    fn git_output(&self, args: &[&str], input: &[u8]) -> Output {
        use std::io::Write;
        let mut child = Self::command(self.base())
            .arg(format!("--git-dir={}", self.store.display()))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn git");
        let mut stdin = child.stdin.take().expect("stdin");
        let input = input.to_vec();
        let writer = thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().expect("wait for git");
        writer.join().expect("writer").expect("write input");
        output
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.git_output(args, &[]);
        text(&checked(output, &format!("git {args:?}")))
    }

    fn blob(&self, bytes: &[u8]) -> String {
        let output = self.git_output(&["hash-object", "-w", "--stdin"], bytes);
        text(&checked(output, "hash-object"))
    }

    /// The root's object ID, or `None`; never follows a symbolic ref.
    fn root(&self) -> Option<String> {
        let output = self.git_output(&["rev-parse", "-q", "--verify", STATE_REF], &[]);
        output.status.success().then(|| text(&output.stdout))
    }

    /// `ls-tree` rows of `treeish`, as text.
    fn ls_tree(&self, args: &[&str]) -> Vec<String> {
        let mut all = vec!["ls-tree"];
        all.extend_from_slice(args);
        self.git(&all).lines().map(str::to_owned).collect()
    }

    /// Entry path and blob of every entry under `root`.
    fn entries(&self, root: &str) -> Vec<(String, String)> {
        self.ls_tree(&["-r", root])
            .iter()
            .map(|row| {
                let (meta, path) = row.split_once('\t').expect("ls-tree row");
                let oid = meta.rsplit(' ').next().expect("oid");
                (path.to_owned(), oid.to_owned())
            })
            .collect()
    }

    fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment = clean_environment();
        environment.retain(|(name, _)| name != "TMPDIR");
        environment.push(("TMPDIR".into(), self.temp().into()));
        environment
    }

    fn backend(&self) -> GitCli {
        GitCli::new(&Store::with_environment(&self.store, self.environment()))
    }

    /// A backend whose `git` is `stub`, with a fake clock.
    fn stubbed(&self, stub: &Stub, clock: Arc<dyn Clock>) -> GitCli {
        let mut environment = self.environment();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut joined = OsString::from(stub.dir.as_os_str());
        joined.push(":");
        joined.push(path);
        environment.retain(|(name, _)| name != "PATH");
        environment.push(("PATH".into(), joined));
        GitCli::new(&Store::with_environment(&self.store, environment)).with_clock(clock)
    }

    fn private_indexes(&self) -> Vec<PathBuf> {
        fs::read_dir(self.temp())
            .expect("read tmp")
            .map(|entry| entry.expect("entry").path())
            .collect()
    }
}

fn checked(output: Output, what: &str) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{what} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

fn put(path: &str, blob: &str) -> Edit {
    Edit::Put {
        path: path.into(),
        blob: blob.into(),
    }
}

fn delete(path: &str) -> Edit {
    Edit::Delete { path: path.into() }
}

fn published(publication: Publication, what: &str) -> String {
    match publication {
        Publication::Published(root) => root,
        other => panic!("{what}: expected a publication, got {other:?}"),
    }
}

/// A clock that only moves when it is told to sleep.
struct FakeClock {
    base: Instant,
    offset: Mutex<Duration>,
    sleeps: Mutex<Vec<Duration>>,
    /// Advance only once this file exists; until then a sleep yields and
    /// leaves the time unchanged, so the clock follows the stub's progress.
    gate: Option<PathBuf>,
    /// After advancing, yield until this file is gone: a busy ref lock
    /// is retried only after its holder released it.
    released: Option<PathBuf>,
}

impl FakeClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            offset: Mutex::new(Duration::ZERO),
            sleeps: Mutex::new(Vec::new()),
            gate: None,
            released: None,
        }
    }

    fn sleeps(&self) -> Vec<Duration> {
        self.sleeps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.base + *self.offset.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sleep(&self, duration: Duration) {
        if self.gate.as_ref().is_some_and(|gate| !gate.exists()) {
            thread::yield_now();
            return;
        }
        *self.offset.lock().unwrap_or_else(PoisonError::into_inner) += duration;
        self.sleeps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(duration);
        if let Some(lock) = &self.released {
            while lock.exists() {
                thread::yield_now();
            }
        }
    }
}

/// Records each pause alongside the number of publication attempts so far.
/// Optionally releases a planted lock on the first pause.
struct RetryClock {
    inner: FakeClock,
    call_log: PathBuf,
    lock: Option<PathBuf>,
    pauses: Mutex<Vec<(usize, Duration)>>,
}

impl RetryClock {
    fn new(stub: &Stub, lock: Option<PathBuf>) -> Self {
        Self {
            inner: FakeClock::new(),
            call_log: stub.log.clone(),
            lock,
            pauses: Mutex::new(Vec::new()),
        }
    }

    fn pauses(&self) -> Vec<(usize, Duration)> {
        self.pauses.lock().expect("retry pauses").clone()
    }
}

impl Clock for RetryClock {
    fn now(&self) -> Instant {
        self.inner.now()
    }

    fn sleep(&self, duration: Duration) {
        let attempts = fs::read_to_string(&self.call_log)
            .expect("publication attempts")
            .lines()
            .filter(|line| *line == "update-ref")
            .count();
        self.pauses
            .lock()
            .expect("retry pauses")
            .push((attempts, duration));
        if let Some(lock) = &self.lock {
            let _ = fs::remove_file(lock);
        }
        self.inner.sleep(duration);
    }
}

/// A `git` on `PATH` that logs each subcommand, and for `update-ref` its
/// input and environment, then runs the real Git. With a stall it blocks
/// forever in `update-ref` after recording its process ID.
struct Stub {
    dir: PathBuf,
    log: PathBuf,
    marker: PathBuf,
}

impl Stub {
    fn new(base: &Path, stall: bool) -> Self {
        Self::stalling_in(base, stall.then_some("update-ref"))
    }

    /// A stub that blocks forever in the subcommand `stall`, if any, after
    /// recording its process ID.
    fn stalling_in(base: &Path, stall: Option<&str>) -> Self {
        let dir = base.join("stub");
        fs::create_dir(&dir).expect("stub dir");
        let log = base.join("git.log");
        let marker = base.join("stalled");
        let fifo = base.join("never");
        let real = real_git();
        let stall_lines = if let Some(sub) = stall {
            let made = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
            assert!(made.success(), "mkfifo");
            format!(
                "if [ \"$sub\" = '{sub}' ]; then\n  echo $$ > '{marker}.tmp' && mv '{marker}.tmp' '{marker}'\n  read never < '{fifo}'\nfi\n",
                marker = marker.display(),
                fifo = fifo.display()
            )
        } else {
            String::new()
        };
        let script = format!(
            r#"#!/bin/sh
sub=; skip=
for a do
  if [ -n "$skip" ]; then skip=; continue; fi
  case $a in -c) skip=1 ;; --git-dir=*) ;; *) sub=$a; break ;; esac
done
printf '%s\n' "$sub" >> '{log}'
if [ "$sub" = update-ref ]; then
  input=$(cat)
  printf '%s\n--\n' "$input" >> '{log}.stdin'
  env > '{log}.env'
fi
{stall_lines}if [ "$sub" = update-ref ]; then
  printf '%s\n' "$input" | '{real}' "$@"
  exit $?
fi
exec '{real}' "$@"
"#,
            log = log.display(),
            real = real.display(),
        );
        let git = dir.join("git");
        fs::write(&git, script).expect("write stub");
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("chmod stub");
        Self { dir, log, marker }
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn inputs(&self) -> Vec<String> {
        fs::read_to_string(format!("{}.stdin", self.log.display()))
            .unwrap_or_default()
            .split("\n--\n")
            .filter(|input| !input.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn environment(&self) -> String {
        fs::read_to_string(format!("{}.env", self.log.display())).expect("stub environment")
    }
}

fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("git on PATH")
}

/// Whether a process with this ID still exists.
fn alive(pid: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .expect("kill -0")
        .success()
}

#[test]
fn golden_create_then_two_updates_in_both_formats() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let job = backend.write_blob(b"job: a\n", None).expect("blob");
        let path = backend.write_blob(b"path: x\n", None).expect("blob");
        assert_eq!(job.len(), fixture.width(), "{format}");
        assert_eq!(
            fixture.git(&["cat-file", "blob", &job]),
            "job: a",
            "{format}"
        );

        let first = published(backend.publish(None, &[put("jobs/a", &job)], None), format);
        assert_eq!(fixture.root().as_deref(), Some(first.as_str()), "{format}");
        assert_eq!(
            fixture.entries(&first),
            [("jobs/a".to_owned(), job.clone())]
        );

        let second = published(
            backend.publish(Some(&first), &[put("paths/x", &path)], None),
            format,
        );
        assert_eq!(fixture.root().as_deref(), Some(second.as_str()), "{format}");
        assert_eq!(
            fixture.entries(&second),
            [
                ("jobs/a".to_owned(), job.clone()),
                ("paths/x".to_owned(), path.clone())
            ]
        );

        let third = published(
            backend.publish(Some(&second), &[delete("jobs/a")], None),
            format,
        );
        assert_eq!(fixture.root().as_deref(), Some(third.as_str()), "{format}");
        assert_eq!(fixture.entries(&third), [("paths/x".to_owned(), path)]);
        assert!(fixture.private_indexes().is_empty(), "{format}");
    }
}

#[test]
fn create_over_an_existing_root_is_a_mismatch_even_for_the_identical_tree() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let job = fixture.blob(b"job: a\n");
        let edits = [put("jobs/a", &job)];
        let root = published(backend.publish(None, &edits, None), format);
        match backend.publish(None, &edits, None) {
            Publication::RootMismatch(detail) => {
                assert!(detail.contains("reference already exists"), "{detail}");
            }
            other => panic!("{format}: {other:?}"),
        }
        let other = fixture.blob(b"job: b\n");
        assert!(matches!(
            backend.publish(None, &[put("jobs/b", &other)], None),
            Publication::RootMismatch(_)
        ));
        assert_eq!(fixture.root(), Some(root), "{format}");
    }
}

#[test]
fn a_stale_expected_root_is_a_mismatch_and_leaves_the_root_unchanged() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let b = fixture.blob(b"b\n");
        let first = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let second = published(
            backend.publish(Some(&first), &[put("jobs/b", &b)], None),
            format,
        );
        let before = fixture.root();
        assert_eq!(before.as_deref(), Some(second.as_str()));
        let publication = backend.publish(Some(&first), &[delete("jobs/a")], None);
        assert_eq!(publication.reason(), None, "{format}");
        match publication {
            Publication::RootMismatch(detail) => {
                assert!(
                    detail.contains(&format!("but expected {first}")),
                    "{detail}"
                );
            }
            other => panic!("{format}: {other:?}"),
        }
        assert_eq!(fixture.root(), before, "{format}");
    }
}

#[test]
fn a_packed_direct_root_is_updated() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let first = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        fixture.git(&["pack-refs", "--all"]);
        assert!(
            !fixture.store.join(STATE_REF).exists(),
            "{format}: still loose"
        );
        let second = published(
            backend.publish(Some(&first), &[delete("jobs/a")], None),
            format,
        );
        assert_eq!(fixture.root(), Some(second), "{format}");
    }
}

#[test]
fn unchanged_subtrees_keep_their_ids_and_an_emptied_subtree_disappears() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let blob = |bytes: &[u8]| fixture.blob(bytes);
        let (meta, slot, job, path, other) = (
            blob(b"meta\n"),
            blob(b"slot\n"),
            blob(b"job\n"),
            blob(b"path\n"),
            blob(b"other\n"),
        );
        let old = published(
            backend.publish(
                None,
                &[
                    put("sem/gpu/meta", &meta),
                    put("sem/gpu/slots/a", &slot),
                    put("jobs/a", &job),
                    put("paths/src/x.md", &path),
                ],
                None,
            ),
            format,
        );
        let new = published(
            backend.publish(Some(&old), &[put("jobs/b", &other)], None),
            format,
        );
        let subtree = |root: &str, name: &str| -> String {
            fixture
                .ls_tree(&[root, name])
                .into_iter()
                .next()
                .unwrap_or_default()
        };
        for name in ["sem", "paths"] {
            assert_eq!(subtree(&old, name), subtree(&new, name), "{format} {name}");
        }
        assert_eq!(
            subtree(&old, "sem/gpu/slots"),
            subtree(&new, "sem/gpu/slots"),
            "{format}"
        );
        assert_ne!(subtree(&old, "jobs"), subtree(&new, "jobs"), "{format}");

        // Deleting the last entry of a subtree removes the subtree.
        let emptied = published(
            backend.publish(Some(&new), &[delete("paths/src/x.md")], None),
            format,
        );
        let names: Vec<String> = fixture
            .ls_tree(&["--name-only", &emptied])
            .into_iter()
            .collect();
        assert_eq!(names, ["jobs", "sem"], "{format}");
        assert_eq!(subtree(&new, "sem"), subtree(&emptied, "sem"), "{format}");
    }
}

#[test]
fn an_edit_that_recreates_the_identical_root_publishes_it() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let root = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let again = published(
            backend.publish(
                Some(&root),
                &[put("jobs/a", &a), delete("jobs/absent")],
                None,
            ),
            format,
        );
        assert_eq!(again, root, "{format}");
        assert_eq!(fixture.root(), Some(root), "{format}");
    }
}

#[test]
fn a_symbolic_root_introduced_before_publication_never_moves_its_target() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let b = fixture.blob(b"b\n");
        let root = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let target = "refs/private/target";
        fixture.git(&["update-ref", target, &root]);
        fixture.git(&["symbolic-ref", STATE_REF, target]);
        let publication = backend.publish(Some(&root), &[put("jobs/b", &b)], None);
        assert_eq!(
            fixture.git(&["rev-parse", target]),
            root,
            "{format}: target moved"
        );
        if let Publication::Published(next) = &publication {
            // Git replaced the symbolic ref itself with a direct ref.
            let symbolic =
                fixture.git_output(&["symbolic-ref", "--quiet", "--no-recurse", STATE_REF], &[]);
            assert_eq!(symbolic.status.code(), Some(1), "{format}");
            assert_eq!(fixture.root().as_ref(), Some(next), "{format}");
        } else {
            assert_ne!(publication.reason(), None, "{format}: {publication:?}");
        }
    }
}

#[test]
fn a_held_ref_lock_retries_the_same_candidate_then_is_lock_busy_and_stays() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let a = fixture.blob(b"a\n");
        let root = published(
            fixture.backend().publish(None, &[put("jobs/a", &a)], None),
            format,
        );
        let lock = fixture.store.join(format!("{STATE_REF}.lock"));
        fs::write(&lock, b"").expect("plant lock");
        let stub = Stub::new(fixture.base(), false);
        let clock = Arc::new(RetryClock::new(&stub, None));
        let policy = RetryPolicy::LOCK_BUSY;
        let backend = fixture.stubbed(&stub, clock.clone()).with_seed(11);
        let b = fixture.blob(b"b\n");
        let publication = backend.publish(Some(&root), &[put("jobs/b", &b)], None);
        assert_eq!(publication.reason(), Some("store-write"), "{format}");
        match &publication {
            Publication::LockBusy(detail) => assert!(detail.contains("File exists"), "{detail}"),
            other => panic!("{format}: {other:?}"),
        }
        assert!(lock.exists(), "{format}: the lock was removed");
        assert_eq!(fixture.root(), Some(root), "{format}");
        // One candidate: one tree build, then every attempt sends the same transaction.
        let calls = stub.calls();
        let attempts = usize::try_from(policy.attempts).expect("attempts");
        let mut expected = vec![
            "rev-parse",
            "cat-file",
            "read-tree",
            "update-index",
            "write-tree",
        ];
        expected.extend(std::iter::repeat_n("update-ref", attempts));
        assert_eq!(calls, expected, "{format}");
        let inputs = stub.inputs();
        assert_eq!(inputs.len(), attempts, "{format}");
        assert!(inputs.windows(2).all(|pair| pair[0] == pair[1]), "{format}");
        let expected_pauses = [1, 2, 3, 4, 5].map(|attempt| (attempt, Duration::from_millis(20)));
        assert_eq!(clock.pauses(), expected_pauses, "{format}");
        assert!(fixture.private_indexes().is_empty(), "{format}");
    }
}

#[test]
fn a_lock_released_during_the_retry_publishes_the_same_candidate() {
    let fixture = Fixture::new("sha1");
    let a = fixture.blob(b"a\n");
    let root = published(
        fixture.backend().publish(None, &[put("jobs/a", &a)], None),
        "sha1",
    );
    let lock = fixture.store.join(format!("{STATE_REF}.lock"));
    fs::write(&lock, b"").expect("plant lock");
    let stub = Stub::new(fixture.base(), false);
    let clock = Arc::new(RetryClock::new(&stub, Some(lock)));
    let b = fixture.blob(b"b\n");
    let next = published(
        fixture
            .stubbed(&stub, clock.clone())
            .publish(Some(&root), &[put("jobs/b", &b)], None),
        "sha1",
    );
    assert_eq!(fixture.root(), Some(next));
    assert_eq!(clock.pauses(), [(1, Duration::from_millis(20))]);
    assert_eq!(
        stub.calls()
            .iter()
            .filter(|call| *call == "update-ref")
            .count(),
        2
    );
}

/// The `SplitMix64` reference outputs for seed 0, and the documented draw
/// `lower + value % (upper - lower + 1)` in nanoseconds.
#[test]
fn a_seeded_retry_sequence_follows_the_documented_draw() {
    let mut random = SplitMix64::new(0);
    let values: Vec<u64> = (0..3).map(|_| random.next_u64()).collect();
    assert_eq!(
        values,
        [
            0xE220_A839_7B1D_CDAF,
            0x6E78_9E6A_A1B9_65F4,
            0x06C4_5D18_8009_454F
        ]
    );
    let policy = RetryPolicy {
        attempts: 4,
        min: Duration::from_millis(10),
        max: Duration::from_millis(30),
        total: Duration::from_secs(10),
    };
    let start = Instant::now();
    let mut backoff = Backoff::new(policy, SplitMix64::new(0), start);
    let mut now = start;
    let mut delays = Vec::new();
    while let Some(delay) = backoff.next_delay(now, None) {
        now += delay;
        delays.push(delay);
    }
    let windows = [(10u64, 20u64), (15, 30), (15, 30)];
    let expected: Vec<Duration> = windows
        .iter()
        .zip(&values)
        .map(|((lower, upper), value)| {
            let (lower, upper) = (lower * 1_000_000, upper * 1_000_000);
            Duration::from_nanos(lower + value % (upper - lower + 1))
        })
        .collect();
    assert_eq!(delays, expected);
    for (retry, (lower, upper)) in windows.iter().enumerate() {
        assert_eq!(
            backoff.window(u32::try_from(retry).expect("retry")),
            (Duration::from_millis(*lower), Duration::from_millis(*upper))
        );
    }
}

#[test]
fn a_store_without_write_permission_is_an_operational_failure() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let root = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let b = fixture.blob(b"b\n");
        let directories: Vec<PathBuf> = ["objects", "refs"]
            .iter()
            .flat_map(|top| walk(&fixture.store.join(top)))
            .collect();
        for directory in &directories {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o555)).expect("chmod");
        }
        let probe = fixture.store.join("objects/probe");
        if fs::write(&probe, b"").is_ok() {
            // A privileged user ignores directory permissions (the CI container
            // runs as root); the guarded runner's user does not.
            eprintln!(
                "{format}: permissions are not enforced for this user; covered by the obstruction case"
            );
            let _ = fs::remove_file(&probe);
            continue;
        }
        // A new tree cannot be written.
        let fresh = backend.publish(Some(&root), &[put("jobs/b", &b)], None);
        assert!(
            matches!(fresh, Publication::Failed(_)),
            "{format}: {fresh:?}"
        );
        // An identical tree needs no object, and the ref lock cannot be created.
        let same = backend.publish(Some(&root), &[put("jobs/a", &a)], None);
        match &same {
            Publication::Failed(detail) => {
                assert!(detail.contains("Permission denied"), "{detail}");
            }
            other => panic!("{format}: {other:?}"),
        }
        assert_eq!(same.reason(), Some("store-write"), "{format}");
        for directory in &directories {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        assert_eq!(fixture.root(), Some(root), "{format}");
    }
}

/// Every directory under `top`, including `top`.
fn walk(top: &Path) -> Vec<PathBuf> {
    let mut found = vec![top.to_path_buf()];
    let mut index = 0;
    while index < found.len() {
        if let Ok(children) = fs::read_dir(&found[index]) {
            for child in children.flatten() {
                if child.file_type().is_ok_and(|kind| kind.is_dir()) {
                    found.push(child.path());
                }
            }
        }
        index += 1;
    }
    found
}

#[test]
fn an_obstructed_object_store_is_an_operational_failure() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let root = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let b = fixture.blob(b"b\n");
        // Pack every object, then make each object fan-out directory a plain
        // file, so no loose object can be written, whatever the user's privileges.
        // A private ref keeps the unpublished blob reachable, so it is packed too.
        fixture.git(&["update-ref", "refs/private/keep", &b]);
        fixture.git(&["repack", "-a", "-d", "-q"]);
        let mut planted = Vec::new();
        for byte in 0..=255u8 {
            let fan = fixture.store.join(format!("objects/{byte:02x}"));
            if fan.is_dir() {
                fs::remove_dir(&fan).expect("a packed store has no loose objects");
            }
            fs::write(&fan, b"").expect("obstruct");
            planted.push(fan);
        }
        let publication = backend.publish(Some(&root), &[put("jobs/b", &b)], None);
        assert!(
            matches!(publication, Publication::Failed(_)),
            "{format}: {publication:?}"
        );
        assert_eq!(fixture.root(), Some(root), "{format}");
        assert!(fixture.private_indexes().is_empty(), "{format}");
        assert!(
            backend.write_blob(b"new record\n", None).is_err(),
            "{format}"
        );
        for fan in planted {
            fs::remove_file(fan).expect("unobstruct");
        }
    }
}

#[test]
fn invalid_inputs_and_missing_objects_fail_without_publishing() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let backend = fixture.backend();
        let a = fixture.blob(b"a\n");
        let root = published(backend.publish(None, &[put("jobs/a", &a)], None), format);
        let other_width = if format == "sha1" { 64 } else { 40 };
        let blob_id = "invalid blob object id";
        let root_id = "invalid expected root object id";
        let name = "invalid state entry name";
        let absent = "1".repeat(fixture.width());
        let tree_row = format!("{root} is not an existing blob: {root} tree");
        let missing_row = format!("{absent} is not an existing blob: {absent} missing");
        let cases: Vec<(Option<String>, Vec<Edit>, &str)> = vec![
            (
                Some(root.clone()),
                vec![put("jobs/b", &"1".repeat(other_width))],
                blob_id,
            ),
            (
                Some(root.clone()),
                vec![put("jobs/b", &a.to_uppercase())],
                blob_id,
            ),
            (
                Some(root.clone()),
                vec![put("jobs/b", &format!("{}g", &a[1..]))],
                blob_id,
            ),
            (
                Some("1".repeat(other_width)),
                vec![put("jobs/b", &a)],
                root_id,
            ),
            (Some(root.to_uppercase()), vec![put("jobs/b", &a)], root_id),
            (Some(root.clone()), vec![put("../escape", &a)], name),
            (Some(root.clone()), vec![put("jobs/a\tb", &a)], name),
            (Some(root.clone()), vec![delete("")], name),
            // An existing object that is not a blob: the root tree itself.
            (Some(root.clone()), vec![put("jobs/b", &root)], &tree_row),
            // Well-formed, but no such object exists.
            (
                Some(root.clone()),
                vec![put("jobs/b", &absent)],
                &missing_row,
            ),
            (
                Some("2".repeat(fixture.width())),
                vec![put("jobs/b", &a)],
                "could not build the successor state tree",
            ),
        ];
        for (expected, edits, detail) in cases {
            let publication = backend.publish(expected.as_deref(), &edits, None);
            match &publication {
                Publication::Failed(text) => {
                    assert!(text.contains(detail), "{format} {edits:?}: {text}");
                }
                other => panic!("{format} {edits:?}: {other:?}"),
            }
            assert_eq!(fixture.root().as_ref(), Some(&root), "{format} {edits:?}");
            assert!(fixture.private_indexes().is_empty(), "{format} {edits:?}");
        }
    }
}

#[test]
fn a_stalled_update_ref_is_killed_at_the_deadline_and_is_uncertain() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let a = fixture.blob(b"a\n");
        let root = published(
            fixture.backend().publish(None, &[put("jobs/a", &a)], None),
            format,
        );
        let stub = Stub::new(fixture.base(), true);
        let mut clock = FakeClock::new();
        clock.gate = Some(stub.marker.clone());
        let clock = Arc::new(clock);
        let deadline = clock.now() + Duration::from_secs(10);
        let backend = fixture.stubbed(&stub, clock.clone());
        let b = fixture.blob(b"b\n");
        let publication = backend.publish(Some(&root), &[put("jobs/b", &b)], Some(deadline));
        assert!(
            matches!(publication, Publication::Uncertain(_)),
            "{format}: {publication:?}"
        );
        assert_eq!(publication.reason(), Some("store-write"));
        // Killed at the deadline, not before it and not after it.
        assert_eq!(clock.now(), deadline, "{format}");
        let pid = fs::read_to_string(&stub.marker).expect("stub pid");
        assert!(!alive(pid.trim()), "{format}: the stalled git survived");
        assert_eq!(fixture.root(), Some(root), "{format}");
        assert!(fixture.private_indexes().is_empty(), "{format}");
    }
}

/// The reference's words for a publication killed at its budget
/// (`publish_within_budget`, `lib/060-the-transition-plan.sh`).
const BUDGET_DETAIL: &str = "could not publish the state root: the Git call exceeded its 10-second budget and was terminated; whether it published is unknown";

#[test]
fn a_stalled_update_ref_is_killed_at_the_earlier_of_its_budget_and_the_deadline() {
    let deadline_detail =
        "git update-ref was killed at the deadline; the state root may have been published";
    // (caller's deadline after the start, what ends the call, its words)
    let cases: [(Option<u64>, u64, &str); 4] = [
        (None, 10, BUDGET_DETAIL),
        (Some(20), 10, BUDGET_DETAIL),
        (Some(5), 5, deadline_detail),
        // A tie is the caller's deadline.
        (Some(10), 10, deadline_detail),
    ];
    for format in FORMATS {
        for (deadline, ended, detail) in cases {
            let fixture = Fixture::new(format);
            let a = fixture.blob(b"a\n");
            let root = published(
                fixture.backend().publish(None, &[put("jobs/a", &a)], None),
                format,
            );
            let stub = Stub::new(fixture.base(), true);
            let mut clock = FakeClock::new();
            clock.gate = Some(stub.marker.clone());
            let clock = Arc::new(clock);
            let start = clock.now();
            let backend = fixture
                .stubbed(&stub, clock.clone())
                .with_budget(GIT_BUDGET);
            let b = fixture.blob(b"b\n");
            let publication = backend.publish(
                Some(&root),
                &[put("jobs/b", &b)],
                deadline.map(|seconds| start + Duration::from_secs(seconds)),
            );
            assert_eq!(
                publication,
                Publication::Uncertain(detail.into()),
                "{format} {deadline:?}"
            );
            assert_eq!(
                clock.now(),
                start + Duration::from_secs(ended),
                "{format} {deadline:?}"
            );
            let pid = fs::read_to_string(&stub.marker).expect("stub pid");
            assert!(!alive(pid.trim()), "{format}: the stalled git survived");
            assert_eq!(fixture.root(), Some(root), "{format} {deadline:?}");
            assert!(fixture.private_indexes().is_empty(), "{format}");
        }
    }
}

/// A migration transaction killed after Git started may already have
/// committed: its outcome is uncertain, not a failure that moved no ref.
#[test]
fn a_stalled_migration_transaction_is_uncertain_not_a_guaranteed_rollback() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let a = fixture.blob(b"a\n");
        fixture.git(&["update-ref", "refs/locks/jobs/a", &a]);
        let stub = Stub::new(fixture.base(), true);
        let mut clock = FakeClock::new();
        clock.gate = Some(stub.marker.clone());
        let clock = Arc::new(clock);
        let start = clock.now();
        let backend = fixture
            .stubbed(&stub, clock.clone())
            .with_budget(GIT_BUDGET);
        let outcome = backend.migrate(
            &[put("jobs/a", &a)],
            &[("refs/locks/jobs/a".to_owned(), a.clone())],
        );
        assert_eq!(
            outcome,
            Err(Migration::Uncertain(
                "the Git call exceeded its 10-second budget and was terminated; whether the migration published is unknown"
                    .into()
            )),
            "{format}"
        );
        assert_eq!(clock.now(), start + GIT_BUDGET, "{format}");
        let pid = fs::read_to_string(&stub.marker).expect("stub pid");
        assert!(!alive(pid.trim()), "{format}: the stalled git survived");
        assert_eq!(fixture.root(), None, "{format}");
    }
}

#[test]
fn a_stalled_object_write_is_killed_at_its_budget_and_publishes_nothing() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let stub = Stub::stalling_in(fixture.base(), Some("hash-object"));
        let mut clock = FakeClock::new();
        clock.gate = Some(stub.marker.clone());
        let clock = Arc::new(clock);
        let start = clock.now();
        let backend = fixture
            .stubbed(&stub, clock.clone())
            .with_budget(GIT_BUDGET);
        assert_eq!(
            backend.write_blob(b"record\n", None),
            Err(WriteError(
                "git hash-object: the Git call exceeded its 10-second budget and was terminated"
                    .into()
            )),
            "{format}"
        );
        assert_eq!(clock.now(), start + GIT_BUDGET, "{format}");
        let pid = fs::read_to_string(&stub.marker).expect("stub pid");
        assert!(!alive(pid.trim()), "{format}: the stalled git survived");
        assert_eq!(fixture.root(), None, "{format}");
    }
}

#[test]
fn a_deadline_that_passed_before_publication_publishes_nothing() {
    let fixture = Fixture::new("sha1");
    let a = fixture.blob(b"a\n");
    let clock = Arc::new(FakeClock::new());
    let backend = fixture.backend().with_clock(clock.clone());
    let publication = backend.publish(None, &[put("jobs/a", &a)], Some(clock.now()));
    assert!(
        matches!(publication, Publication::Failed(_)),
        "{publication:?}"
    );
    assert_eq!(fixture.root(), None);
}

#[test]
fn git_runs_isolated_under_lc_all_c_and_classifies_in_a_hostile_locale() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let a = fixture.blob(b"a\n");
        let b = fixture.blob(b"b\n");
        let first = published(
            fixture.backend().publish(None, &[put("jobs/a", &a)], None),
            format,
        );
        let second = published(
            fixture
                .backend()
                .publish(Some(&first), &[put("jobs/b", &b)], None),
            format,
        );
        let stub = Stub::new(fixture.base(), false);
        let mut environment = fixture.environment();
        environment.retain(|(name, _)| name != "PATH");
        let mut path = OsString::from(stub.dir.as_os_str());
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        environment.extend(
            [
                ("PATH", path),
                ("LC_ALL", "de_DE.UTF-8".into()),
                ("LANG", "de_DE.UTF-8".into()),
                ("LANGUAGE", "de".into()),
                ("GIT_DIR", "/elsewhere".into()),
                ("GIT_INDEX_FILE", "/elsewhere/index".into()),
                ("GIT_OBJECT_DIRECTORY", "/elsewhere/objects".into()),
                (
                    "GIT_CONFIG_PARAMETERS",
                    "'core.filesreflocktimeout'='5000'".into(),
                ),
                ("GIT_LOCKS_PROBE", "kept".into()),
            ]
            .map(|(name, value)| (OsString::from(name), value)),
        );
        let backend = GitCli::new(&Store::with_environment(&fixture.store, environment));
        let publication = backend.publish(Some(&first), &[delete("jobs/a")], None);
        assert!(
            matches!(publication, Publication::RootMismatch(_)),
            "{format}: {publication:?}"
        );
        assert_eq!(fixture.root(), Some(second), "{format}");
        let seen = stub.environment();
        let lines: Vec<&str> = seen.lines().collect();
        assert!(lines.contains(&"LC_ALL=C"), "{format}: {seen}");
        assert!(lines.contains(&"GIT_LOCKS_PROBE=kept"), "{format}");
        assert!(lines.contains(&"GIT_CONFIG_NOSYSTEM=1"), "{format}");
        for leaked in [
            "GIT_DIR=",
            "GIT_INDEX_FILE=",
            "GIT_OBJECT_DIRECTORY=",
            "GIT_CONFIG_PARAMETERS=",
        ] {
            assert!(
                !lines.iter().any(|line| line.starts_with(leaked)),
                "{format}: {leaked} reached update-ref"
            );
        }
    }
}

/// Publishers that start together from one root: exactly one wins and the
/// other gets a root mismatch, on every run. A busy ref lock is retried only
/// after its holder released it.
#[test]
fn two_publishers_from_one_root_yield_one_publication_and_one_mismatch() {
    let fixture = Arc::new(Fixture::new("sha1"));
    let seed = fixture.blob(b"seed\n");
    let mut root = published(
        fixture
            .backend()
            .publish(None, &[put("jobs/seed", &seed)], None),
        "sha1",
    );
    let lock = fixture.store.join(format!("{STATE_REF}.lock"));
    for run in 0..20 {
        let barrier = Arc::new(Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|side| {
                let fixture = Arc::clone(&fixture);
                let barrier = Arc::clone(&barrier);
                let root = root.clone();
                let mut clock = FakeClock::new();
                clock.released = Some(lock.clone());
                thread::spawn(move || {
                    let blob = fixture.blob(format!("run {run} side {side}\n").as_bytes());
                    let backend = fixture.backend().with_clock(Arc::new(clock));
                    barrier.wait();
                    backend.publish(
                        Some(&root),
                        &[put(&format!("jobs/r{run}s{side}"), &blob)],
                        None,
                    )
                })
            })
            .collect();
        let outcomes: Vec<Publication> = handles
            .into_iter()
            .map(|handle| handle.join().expect("publisher"))
            .collect();
        let winners: Vec<&String> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                Publication::Published(next) => Some(next),
                _ => None,
            })
            .collect();
        let losers = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Publication::RootMismatch(_)))
            .count();
        assert_eq!((winners.len(), losers), (1, 1), "run {run}: {outcomes:?}");
        assert_eq!(fixture.root().as_ref(), Some(winners[0]), "run {run}");
        root = winners[0].clone();
    }
}

/// Several publishers replan from one root under the exported retry policy:
/// the losers pause on different jittered sequences and every publisher stops
/// within the attempt bound.
#[test]
fn contending_publishers_replan_on_distinct_jittered_delays_within_the_bound() {
    const PUBLISHERS: usize = 6;
    let replan = RetryPolicy {
        attempts: 40,
        min: Duration::from_millis(1),
        max: Duration::from_millis(64),
        total: Duration::from_mins(1),
    };
    let fixture = Arc::new(Fixture::new("sha256"));
    let seed = fixture.blob(b"seed\n");
    let root = published(
        fixture
            .backend()
            .publish(None, &[put("jobs/seed", &seed)], None),
        "sha256",
    );
    let lock = fixture.store.join(format!("{STATE_REF}.lock"));
    let barrier = Arc::new(Barrier::new(PUBLISHERS));
    let handles: Vec<_> = (0..PUBLISHERS)
        .map(|publisher| {
            let fixture = Arc::clone(&fixture);
            let barrier = Arc::clone(&barrier);
            let lock = lock.clone();
            let root = root.clone();
            thread::spawn(move || {
                let mut clock = FakeClock::new();
                clock.released = Some(lock);
                let clock = Arc::new(clock);
                let backend = fixture.backend().with_clock(clock.clone());
                let blob = fixture.blob(format!("publisher {publisher}\n").as_bytes());
                let edit = [put(&format!("jobs/p{publisher}"), &blob)];
                let mut backoff = Backoff::new(replan, SplitMix64::from_entropy(), clock.now());
                let mut observed = root;
                let mut attempts = 0u32;
                let mut delays = Vec::new();
                barrier.wait();
                loop {
                    attempts += 1;
                    match backend.publish(Some(&observed), &edit, None) {
                        Publication::Published(_) => return (true, attempts, delays),
                        Publication::RootMismatch(_) | Publication::LockBusy(_) => {}
                        other => panic!("publisher {publisher}: {other:?}"),
                    }
                    let Some(delay) = backoff.next_delay(clock.now(), None) else {
                        return (false, attempts, delays);
                    };
                    delays.push(delay);
                    clock.sleep(delay);
                    observed = fixture.root().expect("a root");
                }
            })
        })
        .collect();
    let results: Vec<(bool, u32, Vec<Duration>)> = handles
        .into_iter()
        .map(|handle| handle.join().expect("publisher"))
        .collect();
    for (done, attempts, _) in &results {
        assert!(*attempts <= replan.attempts, "{attempts} attempts");
        assert!(*done, "a publisher gave up within {attempts} attempts");
    }
    // Only one publisher can win over the shared first root.
    let losers: Vec<&Vec<Duration>> = results
        .iter()
        .map(|(_, _, delays)| delays)
        .filter(|delays| !delays.is_empty())
        .collect();
    assert_eq!(losers.len(), PUBLISHERS - 1);
    for (index, first) in losers.iter().enumerate() {
        for second in &losers[index + 1..] {
            assert_ne!(first, second, "two losers paused in lockstep");
        }
    }
    let entries = fixture.entries(&fixture.root().expect("root"));
    assert_eq!(entries.len(), PUBLISHERS + 1);
}
