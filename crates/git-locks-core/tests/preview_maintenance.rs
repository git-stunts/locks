//! The preview's store-changing operational commands beside the Bash
//! reference (git-stunts/locks#148): `migrate --offline`, `store --objects`
//! and `gc --offline`.
//!
//! Each case builds a store through `bin/git-locks` (and plain Git for legacy
//! layouts and damage), copies it, runs the reference on the store, restores
//! the copy at the same path, and runs the preview. Both runs must print the
//! same lines with the same exit status and leave the same refs and objects;
//! the one masked value is the packed size in KiB after `git gc`, which
//! depends on Git's delta search, not on either implementation. A
//! `store-read` refusal compares its reason and exit status, because the
//! contract leaves the detail of an unreadable store to the implementation.
//! Tests use injected clocks; races and interruptions synchronize on the
//! commit gate's readiness FIFO, a Git shim's FIFO and process exit. No test
//! sleeps or measures time.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

#[path = "preview_maintenance/recover.rs"]
mod recover;

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");
const NOW: u64 = 1_000_000;

/// Which executable runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    Reference,
    Preview,
}

const BOTH: [Program; 2] = [Program::Reference, Program::Preview];

/// The parent's environment minus every `GIT_*` variable and `HOME`.
fn base_environment() -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME")
        .collect();
    environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    environment.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    environment.push(("LC_ALL".into(), "C".into()));
    environment
}

/// The `git` the tests themselves run, found on `PATH`.
fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|candidate| candidate.is_file())
        .expect("git on PATH")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Git in `cwd`; it must succeed.
fn plain_git(args: &[&str], cwd: &Path) -> String {
    let output = Command::new(real_git())
        .env_clear()
        .envs(base_environment())
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run git");
    assert!(output.status.success(), "{args:?}: {output:?}");
    text(&output.stdout).trim_end().to_owned()
}

/// A plain command that must succeed.
fn must(program: &str, args: &[&OsStr]) {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run a helper");
    assert!(output.status.success(), "{program} {args:?}: {output:?}");
}

/// What one run printed and how it exited.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    exit: Option<i32>,
    stdout: String,
    stderr: String,
}

impl From<Output> for Run {
    fn from(output: Output) -> Self {
        Self {
            exit: output.status.code(),
            stdout: text(&output.stdout),
            stderr: text(&output.stderr),
        }
    }
}

impl Run {
    /// The `reason` of a single error line on stderr.
    fn reason(&self) -> String {
        let line = self.stderr.trim_end();
        assert!(!line.contains('\n'), "one error line: {self:?}");
        let rest = line
            .strip_prefix("{\"event\":\"error\",\"reason\":\"")
            .unwrap_or_else(|| panic!("an error line: {self:?}"));
        rest[..rest.find('"').expect("a reason")].to_owned()
    }
}

/// The refs and objects of a store: what two runs must leave alike.
#[derive(Debug, PartialEq, Eq)]
struct Stored {
    refs: String,
    objects: String,
}

/// A subject repository and its store under a private directory, removed
/// when dropped.
struct Fixture {
    root: PathBuf,
    self_mode: bool,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// A subject repository and a missing dedicated store, or (`self_mode`)
    /// the subject's own Git directory as the store.
    fn new(self_mode: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-maintenance-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        fs::create_dir_all(root.join("shims")).expect("create the shim directory");
        let fixture = Self { root, self_mode };
        plain_git(&["init", "-q", "-b", "main"], &fixture.subject());
        fixture
    }

    /// A dedicated store created by `git init --bare` in `format`.
    fn with_format(format: &str) -> Self {
        let fixture = Self::new(false);
        let store = fixture.store();
        plain_git(
            &[
                "init",
                "-q",
                "--bare",
                &format!("--object-format={format}"),
                store.to_str().expect("UTF-8"),
            ],
            &fixture.root,
        );
        fixture
    }

    fn subject(&self) -> PathBuf {
        self.root.join("subject")
    }

    fn store(&self) -> PathBuf {
        if self.self_mode {
            self.subject().join(".git")
        } else {
            self.root.join("store.git")
        }
    }

    fn pristine(&self) -> PathBuf {
        self.root.join("pristine")
    }

    /// Git against the store; it must succeed.
    fn git(&self, args: &[&str]) -> String {
        let store = format!("--git-dir={}", self.store().display());
        let mut full = vec![store.as_str()];
        full.extend_from_slice(args);
        plain_git(&full, &self.root)
    }

    /// Git against the store with `input` on stdin; it must succeed.
    fn git_input(&self, args: &[&str], input: &str) -> String {
        use std::io::Write as _;
        let mut child = Command::new(real_git())
            .env_clear()
            .envs(base_environment())
            .arg(format!("--git-dir={}", self.store().display()))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run git");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
        let output = child.wait_with_output().expect("wait for git");
        assert!(output.status.success(), "{args:?}: {output:?}");
        text(&output.stdout).trim_end().to_owned()
    }

    /// `program ARGS` in the subject at `now`, with `extra` variables.
    fn command(&self, program: Program, args: &[&str], extra: &[(&str, &OsStr)]) -> Command {
        let mut command = match program {
            Program::Preview => Command::new(PREVIEW),
            Program::Reference => {
                let mut bash = Command::new("bash");
                bash.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"));
                bash
            }
        };
        let selector = if self.self_mode {
            OsString::from("self")
        } else {
            self.store().into_os_string()
        };
        command
            .env_clear()
            .envs(base_environment())
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", NOW.to_string())
            .env("GIT_LOCKS_STORE", selector)
            .env("TMPDIR", &self.root)
            .envs(extra.iter().map(|(name, value)| (name, value)))
            .args(args)
            .current_dir(self.subject())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, program: Program, args: &[&str], extra: &[(&str, &OsStr)]) -> Run {
        self.command(program, args, extra)
            .output()
            .expect("run a CLI")
            .into()
    }

    /// The reference must succeed at `now`.
    fn ok(&self, args: &[&str], now: u64) {
        let now = now.to_string();
        let output = self.run(
            Program::Reference,
            args,
            &[("GIT_LOCKS_NOW", OsStr::new(&now))],
        );
        assert_eq!(output.exit, Some(0), "{args:?}: {output:?}");
    }

    fn stored(&self) -> Stored {
        let mut objects: Vec<String> = self
            .git(&[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ])
            .lines()
            .map(str::to_owned)
            .collect();
        objects.sort();
        Stored {
            refs: self.git(&["for-each-ref", "--format=%(refname) %(objectname)"]),
            objects: objects.join("\n"),
        }
    }

    /// The root's entries: object ID by entry name.
    fn entries(&self) -> BTreeMap<String, String> {
        self.git(&["ls-tree", "-r", "refs/locks/state"])
            .lines()
            .map(|line| {
                let (meta, name) = line.split_once('\t').expect("an ls-tree row");
                let oid = meta.rsplit(' ').next().expect("an object ID");
                (name.to_owned(), oid.to_owned())
            })
            .collect()
    }

    /// Copy the store aside, so both implementations start from it.
    fn save(&self) {
        let _ = fs::remove_dir_all(self.pristine());
        must(
            "cp",
            &[
                OsStr::new("-Rp"),
                self.store().as_os_str(),
                self.pristine().as_os_str(),
            ],
        );
    }

    /// Put the saved copy back at the store's path.
    fn restore(&self) {
        let _ = fs::remove_dir_all(self.store());
        if self.pristine().exists() {
            must(
                "cp",
                &[
                    OsStr::new("-Rp"),
                    self.pristine().as_os_str(),
                    self.store().as_os_str(),
                ],
            );
        }
    }

    /// Run `args` with the reference, then with the preview on a restored
    /// copy of the same store; each run with what it left.
    fn both(&self, args: &[&str], extra: &[(&str, &OsStr)]) -> [(Run, Option<Stored>); 2] {
        if self.store().exists() {
            self.save();
        } else {
            let _ = fs::remove_dir_all(self.pristine());
        }
        BOTH.map(|program| {
            self.restore();
            let run = self.run(program, args, extra);
            let stored = self.store().exists().then(|| self.stored());
            (run, stored)
        })
    }

    /// Turn the root into the legacy per-entry layout: one ref per entry,
    /// and no root.
    fn to_legacy(&self) {
        for (name, oid) in self.entries() {
            self.git(&["update-ref", &format!("refs/locks/{name}"), &oid]);
        }
        self.git(&["update-ref", "-d", "refs/locks/state"]);
    }

    /// A shim on `PATH` ahead of the real one, as `extra` variables.
    fn shim(&self, name: &str, script: &str) -> OsString {
        let file = self.root.join("shims").join(name);
        fs::write(&file, script).expect("write a shim");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).expect("chmod a shim");
        let mut path = self.root.join("shims").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").expect("PATH"));
        path
    }

    fn fifo(&self, name: &str) -> PathBuf {
        let path = self.root.join(name);
        must("mkfifo", &[path.as_os_str()]);
        path
    }
}

/// The same lines, exit status and stored result from both runs.
fn same(runs: &[(Run, Option<Stored>); 2], what: &str) {
    assert_eq!(runs[0], runs[1], "{what}");
}

/// The same `store-read` refusal from both runs, with nothing printed on
/// stdout and the store left as it was.
fn same_unreadable(runs: &[(Run, Option<Stored>); 2], before: Option<&Stored>, what: &str) {
    for (run, stored) in runs {
        assert_eq!(
            (run.exit, run.stdout.as_str(), run.reason().as_str()),
            (Some(2), "", "store-read"),
            "{what}: {run:?}"
        );
        assert_eq!(stored.as_ref(), before, "{what}: the store changed");
    }
}

/// The reference's `doctor` reports a healthy store.
fn healthy(fixture: &Fixture) {
    let doctor = fixture.run(Program::Reference, &["doctor"], &[]);
    assert_eq!(doctor.exit, Some(0), "{doctor:?}");
    assert!(doctor.stdout.contains("\"healthy\":true"), "{doctor:?}");
}

// ------------------------------------------------------------------ migrate

/// A store with every kind of entry: a live reservation with a note, a
/// parent and child, a prefix, an expired reservation, released records
/// whose directory tokens remain, and a semaphore with a slot.
fn populated(fixture: &Fixture) {
    fixture.ok(
        &[
            "claim",
            "--job",
            "live",
            "--holder",
            "alice",
            "--ttl",
            "500",
            "--note",
            "tab\there \"quoted\"",
            "src/a.md",
        ],
        NOW,
    );
    fixture.ok(
        &[
            "claim", "--job", "kid", "--holder", "alice", "--parent", "live", "src/b.md",
        ],
        NOW,
    );
    fixture.ok(&["claim", "--job", "pre", "--holder", "bob", "dist/"], NOW);
    fixture.ok(
        &[
            "claim",
            "--job",
            "old",
            "--holder",
            "carol",
            "--ttl",
            "10",
            "tmp/old.md",
        ],
        NOW - 100,
    );
    fixture.ok(
        &["claim", "--job", "gone", "--holder", "dan", "deep/x/y.md"],
        NOW,
    );
    fixture.ok(&["release", "--job", "gone"], NOW);
    fixture.ok(&["sem", "create", "pool", "--capacity", "2"], NOW);
    fixture.ok(
        &["sem", "acquire", "pool", "--job", "s1", "--holder", "erin"],
        NOW,
    );
}

/// A migrated root: no legacy ref remains, the reference's `doctor` is
/// healthy, and the root holds every legacy entry.
fn migrated(fixture: &Fixture, legacy: &BTreeMap<String, String>) {
    let refs = fixture.git(&["for-each-ref", "--format=%(refname)", "refs/locks/"]);
    assert_eq!(refs, "refs/locks/state", "a legacy ref remains");
    assert_eq!(&fixture.entries(), legacy);
    healthy(fixture);
}

#[test]
fn migrate_imports_each_legacy_fixture_as_the_reference_does() {
    for name in ["populated", "expired only", "semaphore only"] {
        let fixture = Fixture::new(false);
        match name {
            "populated" => populated(&fixture),
            "expired only" => {
                for job in ["e1", "e2"] {
                    fixture.ok(
                        &[
                            "claim", "--job", job, "--holder", "h", "--ttl", "5", "x/y.md",
                        ],
                        NOW - 1000,
                    );
                    fixture.ok(&["release", "--job", job], NOW - 1000);
                }
                fixture.ok(
                    &[
                        "claim", "--job", "e3", "--holder", "h", "--ttl", "5", "z.md",
                    ],
                    NOW - 1000,
                );
            }
            _ => {
                fixture.ok(&["sem", "create", "only", "--capacity", "1"], NOW);
                fixture.ok(
                    &["sem", "acquire", "only", "--job", "j", "--holder", "h"],
                    NOW,
                );
            }
        }
        let legacy = fixture.entries();
        fixture.to_legacy();
        let runs = fixture.both(&["migrate", "--offline"], &[]);
        same(&runs, name);
        let run = &runs[1].0;
        assert_eq!(run.exit, Some(0), "{name}: {run:?}");
        assert!(
            run.stdout.starts_with(
                "{\"event\":\"migrated\",\"format\":\"git-locks-state/1\",\"root\":\""
            ),
            "{name}: {run:?}"
        );
        assert!(
            run.stdout
                .ends_with(&format!(",\"entries\":{}}}\n", legacy.len())),
            "{name}: {run:?}"
        );
        migrated(&fixture, &legacy);
    }
}

#[test]
fn migrate_of_an_empty_or_missing_store_publishes_an_empty_root() {
    // The store is created first, as `resolve_store` creates it, and an
    // empty legacy layout becomes an empty root.
    let fixture = Fixture::new(false);
    let runs = fixture.both(&["migrate", "--offline"], &[]);
    same(&runs, "missing store");
    assert_eq!(runs[1].0.exit, Some(0), "{:?}", runs[1].0);
    assert!(runs[1].0.stdout.ends_with(",\"entries\":0}\n"));
    migrated(&fixture, &BTreeMap::new());
    let again = fixture.both(&["migrate", "--offline"], &[]);
    same(&again, "already migrated empty store");
}

#[test]
fn migrate_distinguishes_lost_publication_receipt_from_rejection() {
    let fixture = Fixture::new(false);
    fixture.ok(
        &["claim", "--job", "live", "--holder", "alice", "src/a.md"],
        NOW,
    );
    let legacy = fixture.entries();
    fixture.to_legacy();
    let authority = fixture.stored().refs;
    let lock = fixture.store().join("refs/locks/state.lock");
    fs::write(&lock, "competing writer\n").expect("create the held state lock");

    let refused = fixture.run(Program::Preview, &["migrate", "--offline"], &[]);
    eprintln!("definite Git refusal: {refused:?}");
    assert_eq!(refused.exit, Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty(), "{refused:?}");
    assert_eq!(refused.reason(), "store-write");
    assert!(
        refused.stderr.contains("offline migration failed:"),
        "{refused:?}"
    );
    assert!(refused.stderr.contains("state.lock"), "{refused:?}");
    assert_eq!(
        fixture.stored().refs,
        authority,
        "Git changed the legacy refs"
    );
    fs::remove_file(lock).expect("release the fixture's state lock");

    // Real Git receives and commits the CLI's transaction. The transport
    // then dies without returning either the Git output or its exit status.
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" update-ref \"*\" --stdin \"*) '{}' \"$@\" >/dev/null || exit \"$?\"; kill -KILL \"$$\";; esac\nexec '{}' \"$@\"\n",
            real_git().display(),
            real_git().display()
        ),
    );
    let lost = fixture.run(
        Program::Preview,
        &["migrate", "--offline"],
        &[("PATH", &path)],
    );
    eprintln!("lost receipt after Git committed: {lost:?}");
    migrated(&fixture, &legacy);
    assert_eq!(lost.exit, Some(2), "{lost:?}");
    assert!(lost.stdout.is_empty(), "{lost:?}");
    assert_eq!(lost.reason(), "store-write");
    assert!(
        lost.stderr
            .contains("offline migration may have published; run git locks doctor"),
        "a lost receipt must report uncertain publication: {lost:?}"
    );
}

#[test]
fn migrate_of_a_migrated_store_reports_its_root_and_changes_nothing() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let root = fixture.git(&["rev-parse", "refs/locks/state"]);
    let before = fixture.stored();
    let runs = fixture.both(&["migrate", "--offline"], &[]);
    same(&runs, "migrated store");
    assert!(runs[1].0.stdout.contains(&format!("\"root\":\"{root}\"")));
    assert_eq!(runs[1].1.as_ref(), Some(&before));
}

#[test]
fn migrate_without_the_offline_assertion_is_usage_and_writes_nothing() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    fixture.to_legacy();
    let before = fixture.stored();
    let runs = fixture.both(&["migrate"], &[]);
    same(&runs, "migrate without --offline");
    assert_eq!(runs[1].0.exit, Some(2));
    assert_eq!(runs[1].0.reason(), "usage");
    assert!(runs[1].0.stderr.contains("--offline"));
    assert_eq!(runs[1].1.as_ref(), Some(&before));
}

#[test]
fn migrate_refuses_an_unhealthy_legacy_store_with_the_reference_line() {
    // A legacy record without an acquisition (0.3.0) and a job ref naming
    // another job's record: doctor findings, so nothing is migrated.
    for damage in ["no acquisition", "wrong job"] {
        let fixture = Fixture::new(false);
        fixture.ok(&["claim", "--job", "a", "--holder", "h", "a.md"], NOW);
        fixture.ok(&["claim", "--job", "b", "--holder", "h", "b.md"], NOW);
        fixture.to_legacy();
        let a = fixture.git(&["rev-parse", "refs/locks/jobs/a"]);
        if damage == "no acquisition" {
            let record = fixture.git(&["cat-file", "blob", &a]);
            let mut old = String::new();
            for line in record
                .lines()
                .filter(|line| !line.starts_with("acquisition: "))
            {
                old.push_str(line);
                old.push('\n');
            }
            let oid = fixture.git_input(&["hash-object", "-w", "--stdin"], &old);
            fixture.git(&["update-ref", "refs/locks/jobs/a", &oid]);
        } else {
            fixture.git(&["update-ref", "refs/locks/jobs/b", &a]);
        }
        let before = fixture.stored();
        let runs = fixture.both(&["migrate", "--offline"], &[]);
        same(&runs, damage);
        let run = &runs[1].0;
        assert_eq!((run.exit, run.reason().as_str()), (Some(2), "store-read"));
        assert!(
            run.stderr
                .contains("legacy state is unhealthy; repair with the old client before migration"),
            "{damage}: {run:?}"
        );
        assert_eq!(runs[1].1.as_ref(), Some(&before), "{damage}");
    }
}

#[test]
fn migrate_refuses_a_root_beside_legacy_refs() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let a = fixture.entries()["jobs/live"].clone();
    fixture.git(&["update-ref", "refs/locks/jobs/live", &a]);
    let before = fixture.stored();
    let runs = fixture.both(&["migrate", "--offline"], &[]);
    same_unreadable(&runs, Some(&before), "root beside legacy refs");
}

#[test]
fn migrate_reports_coexisting_authorities_before_malformed_legacy_names() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let job = &fixture.entries()["jobs/live"];
    fixture.git(&["update-ref", "refs/locks/jobs/live@x", job]);
    let before = fixture.stored();
    let runs = fixture.both(&["migrate", "--offline"], &[]);
    same_unreadable(&runs, Some(&before), "root beside a malformed legacy ref");
    for (run, _) in runs {
        assert!(
            run.stderr.contains("state root and legacy refs coexist"),
            "{run:?}"
        );
    }
}

#[test]
fn migrate_keeps_the_doctor_lease_clock_for_validation() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    fixture.to_legacy();
    let clock = fixture.root.join("lease-clock");
    fs::write(&clock, format!("{NOW}\n")).expect("initialize test clock");
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" --stdin-paths \"*) printf 'invalid clock\\n' > '{}';; esac\nexec '{}' \"$@\"\n",
            clock.display(),
            real_git().display()
        ),
    );
    let run: Run = fixture
        .command(
            Program::Preview,
            &["migrate", "--offline"],
            &[("PATH", &path)],
        )
        .env_remove("GIT_LOCKS_NOW")
        .env("GIT_LOCKS_CLOCK", &clock)
        .output()
        .expect("run migrate")
        .into();
    assert_eq!(run.exit, Some(0), "{run:?}");
    assert!(run.stdout.contains("\"event\":\"migrated\""), "{run:?}");
    assert_eq!(
        fs::read_to_string(clock).expect("test clock"),
        "invalid clock\n"
    );
}

/// A legacy ref whose entry name breaks the state name rule (Git accepts
/// `+`, `@` and non-ASCII bytes in ref names) must never reach a published
/// root that every later read refuses. Both implementations report
/// `store-read` and leave the legacy store unchanged.
#[test]
fn migrate_refuses_a_legacy_name_outside_the_entry_rule() {
    for bad in ["dirs/a+b", "jobs/live@x", "jobs/\u{fc}"] {
        let fixture = Fixture::new(false);
        populated(&fixture);
        let entries = fixture.entries();
        let kind = bad.split('/').next().expect("a kind");
        let (_, oid) = entries
            .iter()
            .find(|(name, _)| name.starts_with(&format!("{kind}/")))
            .expect("an entry of the kind");
        let oid = oid.clone();
        fixture.to_legacy();
        fixture.git(&["update-ref", &format!("refs/locks/{bad}"), &oid]);
        let before = fixture.stored();
        let runs = fixture.both(&["migrate", "--offline"], &[]);
        same_unreadable(&runs, Some(&before), bad);
        same(&runs, bad);
        let run = &runs[0].0;
        assert!(
            run.stderr.contains("invalid legacy state entry name"),
            "{bad}: {run:?}"
        );
    }
}

// ----------------------------------------------------------- store --objects

#[test]
fn store_objects_counts_as_the_reference_does() {
    for self_mode in [false, true] {
        let fixture = Fixture::new(self_mode);
        populated(&fixture);
        fixture.git_input(&["hash-object", "-w", "--stdin"], "garbage\n");
        let runs = fixture.both(&["store", "--objects"], &[]);
        same(&runs, "store --objects");
        let run = &runs[1].0;
        assert_eq!(run.exit, Some(0), "{run:?}");
        assert!(run.stdout.contains(",\"objects\":{\"loose\":"), "{run:?}");
        assert!(!run.stdout.contains("\"unreachable\":0,"), "{run:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn store_objects_streams_listings_under_a_memory_limit() {
    let fixture = Fixture::new(false);
    populated(&fixture);
    let total = 1_000_000;
    let reach = fixture
        .git(&[
            "rev-list",
            "--objects",
            "--all",
            "--reflog",
            "--indexed-objects",
        ])
        .lines()
        .count();
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" --batch-all-objects \"*) exec awk 'BEGIN {{ for (i=0;i<{total};i++) printf \"%040d\\n\", i }}';; esac\nexec '{}' \"$@\"\n",
            real_git().display()
        ),
    );
    let preview = fixture.command(
        Program::Preview,
        &["store", "--objects"],
        &[("PATH", &path)],
    );
    // The 41 MB listing exceeds the preview process's 32 MiB address space.
    let run: Run = Command::new("sh")
        .args(["-c", "ulimit -v 32768 && exec \"$@\"", "sh", PREVIEW])
        .args(preview.get_args())
        .env_clear()
        .envs(
            preview
                .get_envs()
                .filter_map(|(key, value)| value.map(|value| (key, value))),
        )
        .current_dir(fixture.subject())
        .output()
        .expect("run store --objects")
        .into();
    assert_eq!(run.exit, Some(0), "{run:?}");
    assert!(
        run.stdout
            .contains(&format!("\"unreachable\":{},", total - reach)),
        "{run:?}"
    );
}

#[test]
fn store_objects_on_a_store_missing_a_reachable_object_is_store_read() {
    let fixture = Fixture::new(false);
    fixture.ok(&["claim", "--job", "a", "--holder", "h", "a.md"], NOW);
    let record = fixture.entries()["jobs/a"].clone();
    fs::remove_file(
        fixture
            .store()
            .join("objects")
            .join(&record[..2])
            .join(&record[2..]),
    )
    .expect("remove a reachable object");
    let runs = fixture.both(&["store", "--objects"], &[]);
    same(&runs, "store --objects, missing object");
    let run = &runs[1].0;
    assert_eq!((run.exit, run.reason().as_str()), (Some(2), "store-read"));
    assert!(run.stderr.contains("git rev-list"), "{run:?}");
}

// ----------------------------------------------------------------------- gc

/// A maintained line with the packed size after `git gc` masked.
fn masked(line: &str) -> String {
    let Some(after) = line.find("\"after\":") else {
        return line.to_owned();
    };
    let kib = after + line[after..].find("\"kib\":").expect("kib") + "\"kib\":".len();
    let end = kib
        + line[kib..]
            .find(|character: char| !character.is_ascii_digit())
            .expect("the end of kib");
    format!("{}N{}", &line[..kib], &line[end..])
}

/// Both implementations' `gc --offline`: the same masked lines, exit status,
/// refs and objects.
fn same_gc(fixture: &Fixture, extra: &[(&str, &OsStr)], what: &str) -> [(Run, Option<Stored>); 2] {
    let mut runs = fixture.both(&["gc", "--offline"], extra);
    for (run, _) in &mut runs {
        run.stdout = masked(&run.stdout);
    }
    same(&runs, what);
    runs
}

/// Claims, releases, sweeps and a semaphore cycle: records only directory
/// tokens keep, and unreachable objects.
fn churned(fixture: &Fixture) {
    fixture.ok(&["sem", "create", "pool", "--capacity", "2"], NOW);
    for round in 0..2 {
        fixture.ok(
            &["claim", "--job", "a", "--holder", "alice", "src/a/x.md"],
            NOW,
        );
        fixture.ok(&["claim", "--job", "b", "--holder", "bob", "docs/"], NOW);
        fixture.ok(
            &["sem", "acquire", "pool", "--job", "s1", "--holder", "alice"],
            NOW,
        );
        fixture.ok(&["extend", "--job", "a", "--ttl", "200"], NOW);
        fixture.ok(&["release", "--job", "a", "--job", "b"], NOW);
        fixture.ok(&["sem", "release", "pool", "--job", "s1"], NOW);
        fixture.ok(
            &[
                "claim",
                "--job",
                &format!("e{round}"),
                "--holder",
                "erin",
                "--ttl",
                "10",
                "tmp/e.md",
            ],
            NOW,
        );
        fixture.ok(&["sweep"], NOW + 20);
    }
    fixture.ok(
        &["claim", "--job", "keep", "--holder", "kim", "lib/k.md"],
        NOW,
    );
}

#[test]
fn offline_transactions_report_git_stdout_and_stderr_in_order() {
    for operation in ["migrate", "gc"] {
        let fixture = Fixture::new(false);
        churned(&fixture);
        if operation == "migrate" {
            fixture.to_legacy();
        }
        let before = fixture.stored().refs;
        let path = fixture.shim(
            "git",
            &format!(
                "#!/bin/sh\ncase \" $* \" in *\" update-ref \"*\" --stdin \"*) printf 'start: ok\\n'; printf 'fatal: injected failure\\n' >&2; printf 'after: ok\\n'; exit 128;; esac\nexec '{}' \"$@\"\n",
                real_git().display()
            ),
        );
        let runs = fixture.both(&[operation, "--offline"], &[("PATH", &path)]);
        assert_eq!(runs[0].0, runs[1].0, "{operation}");
        let run = &runs[1].0;
        assert_eq!(run.reason(), "store-write", "{operation}: {run:?}");
        assert!(
            run.stderr
                .contains(r"start: ok\nfatal: injected failure\nafter: ok"),
            "{run:?}"
        );
        assert_eq!(fixture.stored().refs, before, "the authority changed");
    }
}

#[test]
fn gc_fails_on_the_first_held_state_lock() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let lock = fixture.store().join("refs/locks/state.lock");
    let attempts = fixture.root.join("attempts");
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" update-ref \"*\" --stdin \"*) printf 'attempt\\n' >> '{}'; printf 'writer\\n' > '{}';; esac\nexec '{}' \"$@\"\n",
            attempts.display(),
            lock.display(),
            real_git().display()
        ),
    );
    for program in BOTH {
        let before = fixture.entries();
        let run = fixture.run(program, &["gc", "--offline"], &[("PATH", &path)]);
        assert_eq!(run.reason(), "store-write", "{program:?}: {run:?}");
        assert_eq!(
            fs::read_to_string(&attempts).expect("recorded update-ref calls"),
            "attempt\n",
            "{program:?}: {run:?}"
        );
        assert_eq!(fs::read_to_string(&lock).expect("held lock"), "writer\n");
        assert_eq!(fixture.entries(), before, "the root changed");
        fs::remove_file(&attempts).expect("reset attempts log");
        fs::remove_file(&lock).expect("remove synthetic writer lock");
    }
}

struct PrunedGc {
    release: Option<fs::File>,
    events: mpsc::Receiver<Event>,
}

impl PrunedGc {
    fn finish(mut self) -> Run {
        use std::io::Write as _;

        self.release
            .as_mut()
            .expect("the fixture still owns the gate")
            .write_all(b"go\n")
            .expect("complete the Git GC call");
        drop(self.release.take());
        exited(&self.events)
    }
}

impl Drop for PrunedGc {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            // EOF lets the shim and CLI exit before the fixture removes the store.
            drop(release);
            while let Ok(Event::Ready) = self.events.recv() {}
        }
    }
}

fn gc_paused_after_pruning(fixture: &Fixture, program: Program) -> PrunedGc {
    let ready = fixture.fifo("gc-pruned.ready");
    let release = fixture.fifo("gc-pruned.release");
    let gate = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&release)
        .expect("hold the release FIFO open before starting GC");
    let git = real_git();
    let path = fixture.shim(
        "git",
        &format!(
            r"#!/usr/bin/env python3
import os, subprocess, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv('{git}', ['{git}', *sys.argv[1:]])
code = subprocess.call(['{git}', *sys.argv[1:]])
if code:
    sys.exit(code)
release_fd = os.open('{release}', os.O_RDONLY | os.O_NONBLOCK)
os.set_blocking(release_fd, True)
with os.fdopen(release_fd) as gate:
    Path('{ready}').write_text('pruned\n')
    if not gate.readline():
        Path('{abandoned}').write_text('released by fixture cleanup\n')
        sys.exit(1)
",
            git = git.display(),
            release = release.display(),
            ready = ready.display(),
            abandoned = fixture.root.join("gc-pruned.abandoned").display(),
        ),
    );
    let (_, events) = until_ready(
        fixture,
        program,
        &["gc", "--offline"],
        &[("PATH", &path)],
        &ready,
    );
    PrunedGc {
        release: Some(gate),
        events,
    }
}

#[test]
fn a_root_moved_after_pruning_is_refused_and_preserved() {
    let mut runs = Vec::new();
    for program in BOTH {
        let fixture = Fixture::new(false);
        churned(&fixture);
        let garbage = fixture.git_input(&["hash-object", "-w", "--stdin"], "post-prune sentinel\n");
        let gc = gc_paused_after_pruning(&fixture, program);
        let pruned = !fixture.stored().objects.lines().any(|oid| oid == garbage);
        let maintained = fixture.git(&["rev-parse", "refs/locks/state"]);
        // Publish only after real Git finished pruning and before the final read.
        fixture.ok(
            &["claim", "--job", "late", "--holder", "lee", "late.md"],
            NOW,
        );
        let moved = fixture.git(&["rev-parse", "refs/locks/state"]);
        let published = fixture.stored();
        let run = gc.finish();

        assert!(pruned, "{program:?}: real Git did not prune the sentinel");
        assert_ne!(
            moved, maintained,
            "{program:?}: the competing claim did not move the root"
        );
        assert_eq!(run.exit, Some(2), "{program:?}: {run:?}");
        assert!(run.stdout.is_empty(), "{program:?}: {run:?}");
        assert_eq!(run.reason(), "store-write", "{program:?}: {run:?}");
        assert!(
            run.stderr.contains("root moved during maintenance"),
            "{program:?}: {run:?}"
        );
        assert_eq!(fixture.git(&["rev-parse", "refs/locks/state"]), moved);
        assert_eq!(
            fixture.stored(),
            published,
            "{program:?}: the verification modified the store"
        );
        healthy(&fixture);
        runs.push(run);
    }
    assert_eq!(runs[0], runs[1]);
}

#[test]
fn abandoning_the_post_prune_fixture_releases_gc() {
    for program in BOTH {
        let fixture = Fixture::new(false);
        churned(&fixture);
        let gc = gc_paused_after_pruning(&fixture, program);
        let abandoned = std::panic::catch_unwind(|| {
            let _gc = gc;
            panic!("abandon the post-prune fixture after readiness");
        });
        assert!(abandoned.is_err());
        assert_eq!(
            fs::read_to_string(fixture.root.join("gc-pruned.abandoned")).expect("cleanup receipt"),
            "released by fixture cleanup\n",
            "{program:?}"
        );
        healthy(&fixture);
    }
}

#[test]
fn gc_maintains_a_churned_store_as_the_reference_does() {
    for format in ["sha1", "sha256"] {
        let fixture = Fixture::with_format(format);
        churned(&fixture);
        let kept: BTreeMap<String, String> = fixture
            .entries()
            .into_iter()
            .filter(|(name, _)| !name.starts_with("dirs/"))
            .collect();
        let runs = same_gc(&fixture, &[], format);
        let run = &runs[1].0;
        assert_eq!(run.exit, Some(0), "{format}: {run:?}");
        assert!(
            run.stdout.starts_with("{\"event\":\"maintained\""),
            "{run:?}"
        );
        assert!(!run.stdout.contains("\"retired\":0,"), "{format}: {run:?}");
        assert!(
            run.stdout.contains(",\"after\":{\"loose\":0,"),
            "{format}: {run:?}"
        );
        let after: BTreeMap<String, String> = fixture
            .entries()
            .into_iter()
            .filter(|(name, _)| !name.starts_with("dirs/"))
            .collect();
        assert_eq!(after, kept, "{format}: an authority entry changed");
        healthy(&fixture);
        // Maintained again: nothing to retire, and the same root.
        let again = same_gc(&fixture, &[], "second run");
        assert!(again[1].0.stdout.contains("\"retired\":0,"), "{again:?}");
    }
}

#[test]
fn gc_of_an_empty_store_prunes_its_garbage() {
    let fixture = Fixture::new(false);
    fixture.ok(&["list"], NOW);
    fixture.git_input(&["hash-object", "-w", "--stdin"], "garbage\n");
    let runs = same_gc(&fixture, &[], "empty store");
    assert!(
        runs[1].0.stdout.contains("\"root\":null,\"retired\":0,"),
        "{runs:?}"
    );
}

#[test]
fn gc_refuses_before_any_write_as_the_reference_does() {
    // Each case: what it builds, then the reason both must refuse with.
    let cases: [(&str, &str); 6] = [
        ("no offline", "usage"),
        ("self mode", "usage"),
        ("foreign ref", "usage"),
        ("lock file", "store-write"),
        ("too little space", "store-write"),
        ("unsupported entry", "store-read"),
    ];
    for (case, reason) in cases {
        let fixture = Fixture::new(case == "self mode");
        churned(&fixture);
        let mut extra: Vec<(&str, OsString)> = Vec::new();
        let mut args = vec!["gc", "--offline"];
        match case {
            "no offline" => args = vec!["gc", "--offline", "--now"],
            "foreign ref" => {
                let tree = fixture.git(&["write-tree"]);
                let commit = fixture.git(&[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit-tree",
                    &tree,
                    "-m",
                    "project",
                ]);
                fixture.git(&["update-ref", "refs/heads/main", &commit]);
            }
            "lock file" => fs::write(
                fixture.store().join("refs/locks/state.lock"),
                "left by a killed writer\n",
            )
            .expect("write a lock file"),
            "too little space" => extra.push((
                "PATH",
                fixture.shim(
                    "df",
                    "#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted'\necho 'full 100 100 0 100% /'\n",
                ),
            )),
            "unsupported entry" => {
                // A layout a later version could write: an entry this client
                // does not know.
                let blob = fixture.git_input(&["hash-object", "-w", "--stdin"], "x\n");
                let index = fixture.root.join("edit.index");
                let cacheinfo = format!("100644,{blob},format");
                let indexed = |args: &[&str]| {
                    let output = Command::new(real_git())
                        .env_clear()
                        .envs(base_environment())
                        .env("GIT_INDEX_FILE", &index)
                        .arg(format!("--git-dir={}", fixture.store().display()))
                        .args(args)
                        .output()
                        .expect("run git");
                    assert!(output.status.success(), "{args:?}: {output:?}");
                    text(&output.stdout).trim_end().to_owned()
                };
                indexed(&["read-tree", "refs/locks/state"]);
                indexed(&["update-index", "--add", "--cacheinfo", &cacheinfo]);
                let tree = indexed(&["write-tree"]);
                fixture.git(&["update-ref", "refs/locks/state", &tree]);
            }
            _ => {}
        }
        let before = fixture.stored();
        let extra: Vec<(&str, &OsStr)> = extra
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect();
        let runs = fixture.both(&args, &extra);
        if reason == "store-read" {
            same_unreadable(&runs, Some(&before), case);
            continue;
        }
        same(&runs, case);
        let run = &runs[1].0;
        assert_eq!(
            (run.exit, run.stdout.as_str(), run.reason().as_str()),
            (Some(2), "", reason),
            "{case}: {run:?}"
        );
        assert_eq!(
            runs[1].1.as_ref(),
            Some(&before),
            "{case}: the store changed"
        );
    }
}

#[test]
fn gc_of_a_missing_store_creates_nothing() {
    let fixture = Fixture::new(false);
    let runs = fixture.both(&["gc", "--offline"], &[]);
    same(&runs, "missing store");
    let run = &runs[1].0;
    assert_eq!(run.exit, Some(1), "{run:?}");
    assert_eq!(
        run.stderr,
        format!(
            "{{\"event\":\"store-missing\",\"store\":\"{}\"}}\n",
            fixture.store().display()
        )
    );
    assert!(runs[1].1.is_none(), "gc created a store");
}

#[test]
fn gc_accepts_a_store_named_lock_and_refuses_a_lock_inside_it() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let store = fixture.root.join("dedicated.lock");
    fs::rename(fixture.store(), &store).expect("rename the dedicated store");
    let extra = [("GIT_LOCKS_STORE", store.as_os_str())];
    let reference = fixture.run(Program::Reference, &["gc", "--offline"], &extra);
    assert_eq!(reference.exit, Some(2), "{reference:?}");
    assert_eq!(reference.reason(), "store-write", "{reference:?}");
    assert_eq!(
        fixture.run(Program::Reference, &["doctor"], &extra).exit,
        Some(0),
        "the Bash refusal left an unhealthy store"
    );

    let lock = store.join("refs/locks/state.lock");
    fs::write(&lock, "held\n").expect("create a Git lock in the store");

    let refused = fixture.run(Program::Preview, &["gc", "--offline"], &extra);
    assert_eq!(refused.reason(), "store-write", "{refused:?}");
    assert!(
        refused.stderr.contains("refs/locks/state.lock"),
        "{refused:?}"
    );
    assert_eq!(fs::read_to_string(&lock).expect("lock retained"), "held\n");
    fs::remove_file(lock).expect("release the fixture's lock");

    let maintained = fixture.run(Program::Preview, &["gc", "--offline"], &extra);
    assert_eq!(maintained.exit, Some(0), "{maintained:?}");
    assert!(
        maintained.stdout.starts_with("{\"event\":\"maintained\""),
        "{maintained:?}"
    );
    let doctor = fixture.run(Program::Preview, &["doctor"], &extra);
    assert_eq!(doctor.exit, Some(0), "{doctor:?}");
}

#[test]
fn missing_store_reports_the_deepest_overlong_component_first() {
    let fixture = Fixture::new(false);
    let missing = fixture.root.join("missing");
    let outer = "a".repeat(256);
    let inner = "b".repeat(256);
    let store = missing.join(&outer).join(&inner);
    for program in BOTH {
        let run = fixture.run(
            program,
            &["gc", "--offline"],
            &[("GIT_LOCKS_STORE", store.as_os_str())],
        );
        assert_eq!(run.reason(), "store-read", "{program:?}: {run:?}");
        assert!(run.stderr.contains(&inner), "{program:?}: {run:?}");
        assert!(!run.stderr.contains(&outer), "{program:?}: {run:?}");
    }
    assert!(!missing.exists());
}

#[test]
fn a_failing_git_gc_is_store_write_and_keeps_a_healthy_store() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" gc \"*) echo 'fatal: gc failed' >&2; exit 128;; esac\nexec '{}' \"$@\"\n",
            real_git().display()
        ),
    );
    let runs = same_gc(&fixture, &[("PATH", &path)], "failing git gc");
    let run = &runs[1].0;
    assert_eq!(run.reason(), "store-write");
    assert!(run.stderr.contains("gc failed"), "{run:?}");
    healthy(&fixture);
}

/// What a background run sent first: its readiness line, or its exit.
enum Event {
    Ready,
    Exit(Output),
}

/// Start `program` with a FIFO `ready`; return once it is ready, or panic
/// with its output if it exits first. The returned receiver gets the exit.
fn until_ready(
    fixture: &Fixture,
    program: Program,
    args: &[&str],
    extra: &[(&str, &OsStr)],
    ready: &Path,
) -> (u32, mpsc::Receiver<Event>) {
    let mut command = fixture.command(program, args, extra);
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let child = command.spawn().expect("start a CLI");
    let pid = child.id();
    let (sender, events) = mpsc::channel();
    let ready = ready.to_path_buf();
    let reader = sender.clone();
    std::thread::spawn(move || {
        let mut line = String::new();
        if fs::File::open(&ready)
            .and_then(|mut pipe| pipe.read_to_string(&mut line))
            .is_ok()
        {
            let _ = reader.send(Event::Ready);
        }
    });
    std::thread::spawn(move || {
        let _ = sender.send(Event::Exit(child.wait_with_output().expect("wait")));
    });
    match events.recv().expect("an event") {
        Event::Ready => (pid, events),
        Event::Exit(output) => panic!("exited before it was ready: {output:?}"),
    }
}

fn exited(events: &mpsc::Receiver<Event>) -> Run {
    loop {
        if let Event::Exit(output) = events.recv().expect("an exit") {
            return output.into();
        }
    }
}

fn signal(name: &str, pid: u32) {
    must(
        "kill",
        &[
            OsStr::new(&format!("-{name}")),
            OsStr::new(&pid.to_string()),
        ],
    );
}

#[test]
fn sigterm_during_git_gc_is_store_write_and_keeps_a_healthy_store() {
    let mut runs = Vec::new();
    for program in BOTH {
        let fixture = Fixture::new(false);
        churned(&fixture);
        let listed = fixture.run(Program::Reference, &["list"], &[]);
        let ready = fixture.fifo("gc.ready");
        let release = fixture.fifo("gc.release");
        let path = fixture.shim(
            "git",
            &format!(
                "#!/bin/sh\ncase \" $* \" in *\" gc \"*) echo gc > '{}'; read x < '{}'; exit 1;; esac\nexec '{}' \"$@\"\n",
                ready.display(),
                release.display(),
                real_git().display()
            ),
        );
        let (pid, events) = until_ready(
            &fixture,
            program,
            &["gc", "--offline"],
            &[("PATH", &path)],
            &ready,
        );
        signal("TERM", pid);
        let run = exited(&events);
        assert_eq!(run.reason(), "store-write", "{program:?}: {run:?}");
        assert!(run.stderr.contains("cancelled"), "{program:?}: {run:?}");
        healthy(&fixture);
        assert_eq!(fixture.run(Program::Reference, &["list"], &[]), listed);
        runs.push(run);
    }
    assert_eq!(runs[0], runs[1]);
}

struct GcDescendant {
    release: Option<fs::File>,
    pid: String,
    observer: Option<std::process::Child>,
}

impl GcDescendant {
    fn observe(&mut self, pid: &str) {
        pid.clone_into(&mut self.pid);
        self.observer = Some(
            Command::new("python3")
                .args([
                    "-c",
                    r"import os, select, sys
with os.fdopen(os.pidfd_open(int(sys.argv[1])), 'rb') as exited:
    os.write(1, b'1')
    select.select([exited], [], [])
",
                    pid,
                ])
                .stdout(Stdio::piped())
                .spawn()
                .expect("start the descendant observer"),
        );
        let mut ready = [0];
        self.observer
            .as_mut()
            .expect("observer was started")
            .stdout
            .take()
            .expect("observer stdout")
            .read_exact(&mut ready)
            .expect("the observer opened the descendant pidfd");
        assert_eq!(ready, *b"1");
    }

    /// Whether the descendant has exited by now, reaped or not.
    fn has_exited(&self) -> bool {
        fs::read_to_string(format!("/proc/{}/stat", self.pid)).map_or(true, |text| {
            text.rsplit_once(") ")
                .is_some_and(|(_, fields)| fields.starts_with(['Z', 'X']))
        })
    }

    fn finish(mut self) {
        drop(self.release.take());
        assert!(
            self.observer
                .as_mut()
                .expect("descendant observer")
                .wait()
                .expect("wait for the descendant observer")
                .success()
        );
    }
}

impl Drop for GcDescendant {
    fn drop(&mut self) {
        // EOF also releases the descendant when the test abandons the fixture.
        drop(self.release.take());
        if let Some(observer) = self.observer.as_mut() {
            let _ = observer.wait();
        }
    }
}

fn gc_with_descendant(fixture: &Fixture) -> (GcDescendant, u32, mpsc::Receiver<Event>, PathBuf) {
    let ready = fixture.fifo("descendant.ready");
    let release = fixture.fifo("descendant.release");
    let mut guard = GcDescendant {
        release: Some(
            fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&release)
                .expect("hold the descendant release FIFO open"),
        ),
        pid: String::new(),
        observer: None,
    };
    let identity = fixture.root.join("descendant.identity");
    let receipt = fixture.root.join("descendant.receipt");
    let git = real_git();
    let path = fixture.shim(
        "git",
        &format!(
            r"#!/usr/bin/env python3
import os, signal, sys
from pathlib import Path
if 'gc' not in sys.argv[1:]:
    os.execv('{git}', ['{git}', *sys.argv[1:]])
leader = os.getpid()
descendant = os.fork()
if descendant == 0:
    def terminated(_number, _frame):
        # Outlive TERM until the CLI inspects the group, or the fixture closes.
        Path('{receipt}').write_text('TERM\n')
        if os.read(release_fd, 64):
            Path('{receipt}').write_text('TERM, then settlement\n')
        os._exit(0)
    release_fd = os.open('{release}', os.O_RDONLY | os.O_NONBLOCK)
    os.set_blocking(release_fd, True)
    signal.signal(signal.SIGTERM, terminated)
    Path('{identity}').write_text('%s %s %s\n' % (leader, os.getpid(), os.getpgrp()))
    Path('{ready}').write_text('descendant ready\n')
    if not os.read(release_fd, 64):
        Path('{receipt}').write_text('released by fixture cleanup\n')
    os._exit(1)
os.waitpid(descendant, 0)
os._exit(1)
",
            git = git.display(),
            identity = identity.display(),
            ready = ready.display(),
            release = release.display(),
            receipt = receipt.display(),
        ),
    );
    // The state query that settles the group releases a helper that has its TERM.
    fixture.shim(
        "ps",
        &format!(
            r#"#!/bin/sh
case " $* " in *" -p "*) ! grep -qx TERM '{receipt}' 2>/dev/null || echo settled > '{release}' ;; esac
PATH=${{PATH#*:}}
exec ps "$@"
"#,
            receipt = receipt.display(),
            release = release.display(),
        ),
    );
    let (pid, events) = until_ready(
        fixture,
        Program::Preview,
        &["gc", "--offline"],
        &[("PATH", &path)],
        &ready,
    );
    let identity = fs::read_to_string(identity).expect("read the fixture process identity");
    let [leader, descendant, group]: [&str; 3] = identity
        .split_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .expect("Git PID, descendant PID and process group");
    guard.observe(descendant);
    assert_eq!(group, leader, "the descendant was in the Git group");
    assert_ne!(group, pid.to_string(), "Git had its own process group");
    assert_ne!(leader, descendant, "Git spawned a separate descendant");
    (guard, pid, events, receipt)
}

#[test]
fn sigterm_during_git_gc_terminates_a_descendant_in_the_git_group() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let (guard, pid, events, receipt) = gc_with_descendant(&fixture);
    let published = fixture.stored();
    signal("TERM", pid);
    let run = exited(&events);
    assert!(
        guard.has_exited(),
        "the descendant outlived the CLI: {run:?}"
    );
    assert_eq!(
        fs::read_to_string(receipt).expect("signal receipt before CLI exit"),
        "TERM, then settlement\n"
    );
    guard.finish();
    assert_eq!((run.exit, run.stdout.as_str()), (Some(2), ""), "{run:?}");
    assert_eq!(run.reason(), "store-write", "{run:?}");
    assert!(run.stderr.contains("cancelled"), "{run:?}");
    assert_eq!(
        fixture.stored(),
        published,
        "cancelled GC changed authority"
    );
    healthy(&fixture);
}

#[test]
fn abandoning_the_gc_fixture_releases_its_descendant() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let (guard, _, events, receipt) = gc_with_descendant(&fixture);
    let abandoned = std::panic::catch_unwind(|| {
        let _guard = guard;
        panic!("abandon the fixture after readiness");
    });
    assert!(abandoned.is_err());
    let run = exited(&events);
    assert_eq!(
        fs::read_to_string(receipt).expect("cleanup receipt"),
        "released by fixture cleanup\n"
    );
    assert_eq!(run.exit, Some(2), "{run:?}");
    assert_eq!(run.reason(), "store-write", "{run:?}");
    healthy(&fixture);
}

#[test]
fn sigint_during_the_post_gc_read_reports_cancellation() {
    let fixture = Fixture::new(false);
    churned(&fixture);
    let pruned = fixture.root.join("gc.finished");
    let ready = fixture.fifo("post-gc.ready");
    let release = fixture.fifo("post-gc.release");
    let git = real_git();
    let git = git.display();
    let path = fixture.shim(
        "git",
        &format!(
            "#!/bin/sh\ncase \" $* \" in *\" gc \"*) '{git}' \"$@\" && touch '{}'; exit $?;; esac\nif [ -f '{}' ]; then echo reading > '{}'; read x < '{}'; exit 128; fi\nexec '{git}' \"$@\"\n",
            pruned.display(),
            pruned.display(),
            ready.display(),
            release.display()
        ),
    );
    let (pid, events) = until_ready(
        &fixture,
        Program::Preview,
        &["gc", "--offline"],
        &[("PATH", &path)],
        &ready,
    );
    signal("INT", pid);
    fs::write(release, "go\n").expect("finish the post-gc Git command");
    let run = exited(&events);
    assert_eq!(run.reason(), "store-write", "{run:?}");
    assert!(run.stderr.contains("cancelled"), "{run:?}");
    healthy(&fixture);
}

#[test]
fn a_root_moved_before_publication_stops_gc_before_any_pruning() {
    let mut runs = Vec::new();
    for program in BOTH {
        let fixture = Fixture::new(false);
        churned(&fixture);
        let gate = fixture.root.join("gate");
        let ready = fixture.fifo("gate.ready");
        let (_, events) = until_ready(
            &fixture,
            program,
            &["gc", "--offline"],
            &[("GIT_LOCKS_PAUSE_BEFORE_COMMIT", gate.as_os_str())],
            &ready,
        );
        fixture.ok(
            &["claim", "--job", "late", "--holder", "lee", "late.md"],
            NOW,
        );
        let moved = fixture.git(&["rev-parse", "refs/locks/state"]);
        let objects = fixture.stored().objects;
        fs::write(&gate, "").expect("open the gate");
        let run = exited(&events);
        assert_eq!(run.reason(), "store-write", "{program:?}: {run:?}");
        assert!(run.stderr.contains("root moved"), "{program:?}: {run:?}");
        assert_eq!(fixture.git(&["rev-parse", "refs/locks/state"]), moved);
        // Nothing is pruned. The candidate root's tree may be written: the
        // reference builds it before the gate, the preview's backend after.
        let after = fixture.stored().objects;
        let after: BTreeSet<&str> = after.lines().collect();
        let lost: Vec<&str> = objects.lines().filter(|oid| !after.contains(oid)).collect();
        assert!(lost.is_empty(), "{program:?}: pruned {lost:?}");
        runs.push(run);
    }
    assert_eq!(runs[0].exit, runs[1].exit);
    assert_eq!(runs[0].reason(), runs[1].reason());
}

/// Interrupted maintenance: the preview's `gc` killed or terminated at each
/// point where it pauses (after its read, before its publication, and
/// inside `git gc`) leaves a store that both implementations' `doctor`
/// reads alike and finds healthy.
#[test]
fn interrupted_gc_leaves_a_store_both_doctors_find_healthy() {
    for point in ["after read", "before commit", "inside git gc"] {
        for name in ["KILL", "TERM"] {
            let fixture = Fixture::new(false);
            churned(&fixture);
            let gate = fixture.root.join("gate");
            let release = fixture.root.join("gc.release");
            let (variable, ready, value) = match point {
                "after read" => (
                    "GIT_LOCKS_PAUSE_AFTER_READ",
                    fixture.fifo("gate.ready"),
                    gate.clone().into_os_string(),
                ),
                "before commit" => (
                    "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
                    fixture.fifo("gate.ready"),
                    gate.clone().into_os_string(),
                ),
                _ => {
                    let ready = fixture.fifo("gc.ready");
                    must("mkfifo", &[release.as_os_str()]);
                    let path = fixture.shim(
                        "git",
                        &format!(
                            "#!/bin/sh\ncase \" $* \" in *\" gc \"*) echo gc > '{}'; read x < '{}'; exit 1;; esac\nexec '{}' \"$@\"\n",
                            ready.display(),
                            release.display(),
                            real_git().display()
                        ),
                    );
                    ("PATH", ready, path)
                }
            };
            let (pid, events) = until_ready(
                &fixture,
                Program::Preview,
                &["gc", "--offline"],
                &[(variable, &value)],
                &ready,
            );
            signal(name, pid);
            let run = exited(&events);
            assert_ne!(run.exit, Some(0), "{point} {name}: {run:?}");
            if point == "inside git gc" && name == "KILL" {
                // The shim outlived the preview; release it, and it exits
                // without touching the store.
                fs::write(&release, "go\n").expect("release the shim");
            }
            let doctors = BOTH.map(|program| fixture.run(program, &["doctor"], &[]));
            assert_eq!(doctors[0], doctors[1], "{point} {name}");
            healthy(&fixture);
        }
    }
}
