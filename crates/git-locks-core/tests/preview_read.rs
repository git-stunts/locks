//! `git-locks-preview check`, `list`, `show` and `ttl` beside the Bash
//! reference `bin/git-locks` (git-stunts/locks#136). Each case builds a store
//! through the reference at fixed clocks, then runs both implementations'
//! command on the same store at the same `GIT_LOCKS_NOW`. They must print
//! identical stdout and stderr and exit with the same status, and neither
//! may change the `refs/locks/state` OID or add an object.
//!
//! The cross-implementation fixture holds a live reservation with a note,
//! one that expires exactly at the fixed clock, a parent with a child, a
//! `dist/` prefix, an expired prefix, a path under a prefix, Unicode (one
//! normalization form held, the other not) and literal-`*` paths, and a
//! semaphore slot. The edges are an empty store, a store of only semaphore
//! slots and a missing store, which both create. Each corruption of
//! `test/store-integrity.py` and an undecodable record make every command a
//! `store-read` error, exit 2, with nothing on stdout. A seeded generator
//! builds random stores and compares again. Every clock is `GIT_LOCKS_NOW`;
//! no test sleeps or measures time.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

mod support {
    pub mod random;
}
use support::random::Bytes;

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");

/// Which executable runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    Preview,
    Reference,
}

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

/// Git in `cwd`, with `GIT_INDEX_FILE` set to `index` when given.
fn git(args: &[&str], cwd: &Path, index: Option<&Path>, input: Option<&[u8]>) -> Output {
    let mut command = Command::new("git");
    command
        .env_clear()
        .envs(base_environment())
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    command.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let mut child = command.spawn().expect("run git");
    if let Some(input) = input {
        use std::io::Write as _;
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input)
            .expect("write stdin");
    }
    child.wait_with_output().expect("wait for git")
}

/// A subject repository and its store under a private directory, removed
/// when dropped.
struct Fixture {
    root: PathBuf,
    use_default_store: bool,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// What one command printed and its exit status.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    exit: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Answer {
    fn from_output(output: Output) -> Self {
        Self {
            exit: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("UTF-8 stdout"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8 stderr"),
        }
    }

    /// The `reason` of the one `error` line on stderr.
    fn reason(&self) -> Option<&str> {
        let line = self.stderr.strip_suffix('\n')?;
        if line.contains('\n') || !line.starts_with("{\"event\":\"error\"") {
            return None;
        }
        line.split("\"reason\":\"").nth(1)?.split('"').next()
    }
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-read-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        let fixture = Self {
            root,
            use_default_store: false,
        };
        let init = git(
            &["init", "-q", "-b", "main"],
            &fixture.subject(),
            None,
            None,
        );
        assert!(init.status.success(), "{init:?}");
        fixture
    }

    fn subject(&self) -> PathBuf {
        self.root.join("subject")
    }

    fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    /// `program ARGS` in the subject at lease clock `now`, with `extra`
    /// variables.
    fn run_with(
        &self,
        program: Program,
        args: &[&str],
        now: u64,
        extra: &[(&str, &Path)],
    ) -> Output {
        let mut command = match program {
            Program::Preview => Command::new(PREVIEW),
            Program::Reference => {
                let mut bash = Command::new("bash");
                bash.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"));
                bash
            }
        };
        command
            .env_clear()
            .envs(base_environment())
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", now.to_string());
        if self.use_default_store {
            command.env("HOME", self.root.join("home"));
        } else {
            command.env("GIT_LOCKS_STORE", self.store());
        }
        command
            .envs(extra.iter().map(|(name, value)| (*name, *value)))
            .args(args)
            .current_dir(self.subject())
            .stdin(Stdio::null())
            .output()
            .expect("run a CLI")
    }

    fn run(&self, program: Program, args: &[&str], now: u64) -> Output {
        self.run_with(program, args, now, &[])
    }

    /// The reference must succeed.
    fn reference(&self, args: &[&str], now: u64) {
        let output = self.run(Program::Reference, args, now);
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// Git against the store; it must succeed.
    fn store_git(&self, args: &[&str], index: Option<&Path>, input: Option<&[u8]>) -> String {
        let store = self.store();
        let mut full = vec!["--git-dir", store.to_str().expect("UTF-8 store")];
        full.extend_from_slice(args);
        let output = git(&full, &self.root, index, input);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// The root's entries: object ID by entry name.
    fn entries(&self) -> BTreeMap<String, String> {
        self.store_git(&["ls-tree", "-r", "refs/locks/state"], None, None)
            .lines()
            .map(|line| {
                let (meta, name) = line.split_once('\t').expect("an ls-tree row");
                let oid = meta.rsplit(' ').next().expect("an object ID");
                (name.to_owned(), oid.to_owned())
            })
            .collect()
    }

    /// Publish a root of exactly `entries`, built independently of either
    /// implementation's publisher.
    fn publish(&self, entries: &BTreeMap<String, String>) {
        let index = self.root.join("fixture-index");
        let _ = fs::remove_file(&index);
        self.store_git(&["read-tree", "--empty"], Some(&index), None);
        let mut rows = String::new();
        for (name, oid) in entries {
            writeln!(rows, "100644 {oid}\t{name}").expect("write to a String");
        }
        self.store_git(
            &["update-index", "--index-info"],
            Some(&index),
            Some(rows.as_bytes()),
        );
        let tree = self.store_git(&["write-tree"], Some(&index), None);
        self.store_git(&["update-ref", "refs/locks/state", &tree], None, None);
        let _ = fs::remove_file(&index);
    }

    /// Write `bytes` as a blob; its object ID.
    fn blob(&self, bytes: &[u8]) -> String {
        self.store_git(&["hash-object", "-w", "--stdin"], None, Some(bytes))
    }

    /// The `paths/` entry name of `path`.
    fn path_entry(&self, path: &str) -> String {
        format!(
            "paths/{}",
            self.store_git(&["hash-object", "--stdin"], None, Some(path.as_bytes()))
        )
    }

    /// The bytes of the record `entry` names, edited by `edit`, written as a
    /// new blob that replaces every entry naming the old record.
    fn rewrite(&self, entries: &mut BTreeMap<String, String>, entry: &str, edit: (&str, &str)) {
        let old = entries[entry].clone();
        let record = self.store_git(&["cat-file", "blob", &old], None, None);
        assert!(record.contains(edit.0), "{entry}: {record}");
        let new = self.blob(format!("{}\n", record.replace(edit.0, edit.1)).as_bytes());
        for oid in entries.values_mut() {
            if *oid == old {
                oid.clone_from(&new);
            }
        }
    }

    /// The root OID and every object in the store.
    fn authority(&self) -> (String, String) {
        let root = git(
            &[
                "--git-dir",
                self.store().to_str().expect("UTF-8 store"),
                "rev-parse",
                "-q",
                "--verify",
                "refs/locks/state",
            ],
            &self.root,
            None,
            None,
        );
        let objects = self.store_git(
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ],
            None,
            None,
        );
        (String::from_utf8_lossy(&root.stdout).into_owned(), objects)
    }

    /// One implementation's answer at `now`; it must change nothing.
    fn answer(&self, program: Program, args: &[&str], now: u64) -> Answer {
        let before = self.authority();
        let output = self.run(program, args, now);
        assert_eq!(
            self.authority(),
            before,
            "{program:?} {args:?} changed the root or wrote an object"
        );
        Answer::from_output(output)
    }

    /// Both implementations print the same bytes and exit alike at `now`;
    /// the reference's answer.
    fn agree(&self, args: &[&str], now: u64) -> Answer {
        let reference = self.answer(Program::Reference, args, now);
        let preview = self.answer(Program::Preview, args, now);
        assert_eq!(preview, reference, "{args:?} at {now}");
        reference
    }
}

// --------------------------------------------- the cross-implementation fixture

/// When the fixture's reservations are taken.
const CLAIMED: u64 = 1000;
/// The fixed clock: `edge` expires exactly now.
const NOW: u64 = 1100;
/// `é` as one code point and as `e` with a combining acute accent.
const NFC: &str = "docs/caf\u{e9}.md";
const NFD: &str = "docs/cafe\u{301}.md";

fn fixture_store() -> Fixture {
    let fixture = Fixture::new();
    seed_store(&fixture);
    fixture
}

fn seed_store(fixture: &Fixture) {
    // An expired prefix, claimed earlier.
    fixture.reference(
        &[
            "claim", "--job", "old", "--holder", "olga", "--ttl", "50", "old/",
        ],
        900,
    );
    for args in [
        &[
            "claim",
            "--job",
            "live",
            "--holder",
            "alice",
            "--note",
            "first\tnote \"quoted\"",
            "--ttl",
            "300",
            "src/a.md",
            "lit/*.md",
        ][..],
        &[
            "claim", "--job", "edge", "--holder", "bob", "--ttl", "100", "edge.md",
        ],
        &[
            "claim", "--job", "parent", "--holder", "carol", "--ttl", "600", "fam/p.md",
        ],
        &[
            "claim", "--job", "child", "--holder", "carol", "--parent", "parent", "--ttl", "300",
            "fam/c.md",
        ],
        &[
            "claim", "--job", "dist", "--holder", "dave", "--ttl", "600", "dist/",
        ],
        &[
            "claim",
            "--job",
            "uni",
            "--holder",
            "\u{e9}mile \u{2603}",
            "--ttl",
            "600",
            NFC,
        ],
        &[
            "claim",
            "--job",
            "under",
            "--holder",
            "erin",
            "--ttl",
            "600",
            "pkg/sub/x.md",
        ],
        &["sem", "create", "gpu", "--capacity", "2"],
        &[
            "sem", "acquire", "gpu", "--job", "s1", "--holder", "frank", "--ttl", "600",
        ],
    ] {
        fixture.reference(args, CLAIMED);
    }
}

/// Every path the fixture asks `check` about, with what it is at `NOW`.
const PATHS: [(&str, &str); 20] = [
    ("src/a.md", "held"),
    ("src/", "held via src/a.md, a path under the prefix"),
    ("src/b.md", "free"),
    ("lit/*.md", "held: the star is a literal byte"),
    ("lit/x.md", "free: the star is not a pattern"),
    ("edge.md", "expired at equality"),
    ("fam/", "held via fam/c.md: jobs in byte order"),
    ("fam/p.md", "held"),
    ("dist/", "held"),
    ("dist/x/y.md", "held via dist/"),
    ("dist", "free: a file key, not the prefix"),
    (NFC, "held"),
    (NFD, "free: normalization forms stay distinct"),
    ("old/", "expired"),
    ("old/a.md", "free: the prefix above has expired"),
    ("pkg/", "held via pkg/sub/x.md"),
    ("pkg/sub/", "held via pkg/sub/x.md"),
    ("free.md", "free"),
    ("gpu", "free: a semaphore is not a path"),
    ("./src//a.md", "held, reported normalized"),
];

const JOBS: [&str; 10] = [
    "old", "live", "edge", "parent", "child", "dist", "uni", "under", "s1", "nobody",
];

/// The clocks around the fixture's expiries.
const CLOCKS: [u64; 5] = [NOW - 1, NOW, CLAIMED + 300, CLAIMED + 600, 5000];

#[test]
fn check_answers_each_path_as_the_reference_does() {
    let fixture = fixture_store();
    for (path, why) in PATHS {
        let answer = fixture.agree(&["check", path], NOW);
        assert_eq!(answer.stdout.lines().count(), 1, "{path}: {answer:?}");
        let state = answer
            .stdout
            .split("\"state\":\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .expect("a state");
        assert!(why.starts_with(state), "{path}: {state}, expected {why}");
        assert_eq!(answer.exit, Some(i32::from(state == "held")), "{path}");
        assert_eq!(
            answer.stdout.contains("\"via\":"),
            why.contains(" via "),
            "{path}: {answer:?}"
        );
    }
    let all: Vec<&str> = std::iter::once("check")
        .chain(PATHS.iter().map(|(path, _)| *path))
        .collect();
    for now in CLOCKS {
        fixture.agree(&all, now);
    }
}

#[test]
fn list_show_and_ttl_answer_as_the_reference_does() {
    let fixture = fixture_store();
    for now in CLOCKS {
        let list = fixture.agree(&["list"], now);
        assert_eq!((list.exit, list.stdout.lines().count()), (Some(0), 8));
        for job in JOBS {
            let show = fixture.agree(&["show", "--job", job], now);
            let ttl = fixture.agree(&["ttl", "--job", job], now);
            let found = !matches!(job, "s1" | "nobody");
            for answer in [&show, &ttl] {
                assert_eq!(answer.exit, Some(i32::from(!found)), "{job}: {answer:?}");
                assert_eq!(
                    answer.stderr.starts_with("{\"event\":\"missing\""),
                    !found,
                    "{job}"
                );
            }
        }
    }
}

#[test]
fn list_traces_each_blob_it_parses_before_rendering() {
    let fixture = Fixture::new();
    fixture.reference(
        &[
            "claim", "--job", "a", "--holder", "alice", "one.md", "two.md",
        ],
        CLAIMED,
    );
    fixture.reference(
        &["claim", "--job", "b", "--holder", "bob", "three.md"],
        CLAIMED,
    );
    // Metadata is parsed during snapshot validation but never rendered by list.
    fixture.reference(&["sem", "create", "pool", "--capacity", "1"], CLAIMED);
    let entries = fixture.entries();
    let shared_paths = entries
        .iter()
        .filter(|(name, oid)| name.starts_with("paths/") && *oid == &entries["jobs/a"])
        .count();
    assert_eq!(shared_paths, 2);
    let mut expected = [
        entries["jobs/a"].as_str(),
        entries["jobs/b"].as_str(),
        entries["sem/pool/meta"].as_str(),
    ];
    expected.sort_unstable();

    for (program, filename) in [
        (Program::Reference, "reference.trace"),
        (Program::Preview, "preview.trace"),
    ] {
        let trace = fixture.root.join(filename);
        let output = fixture.run_with(program, &["list"], NOW, &[("GIT_LOCKS_TRACE", &trace)]);
        assert!(output.status.success(), "{program:?}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).lines().count(), 2);
        let trace = fs::read_to_string(&trace).expect("a trace");
        let mut parsed: Vec<_> = trace
            .lines()
            .filter_map(|line| line.strip_prefix("parse "))
            .collect();
        parsed.sort_unstable();
        assert_eq!(parsed, expected, "{program:?}: {trace}");
    }
}

/// One root read per invocation, as `snapshot` traces it.
#[test]
fn each_command_reads_one_root() {
    let fixture = fixture_store();
    for args in [
        &["check", "src/", "fam/", "dist/x/y.md"][..],
        &["list"],
        &["show", "--job", "live"],
        &["ttl", "--job", "live"],
    ] {
        let trace = fixture.root.join("trace");
        let _ = fs::remove_file(&trace);
        let output = fixture.run_with(Program::Preview, args, NOW, &[("GIT_LOCKS_TRACE", &trace)]);
        assert!(
            output.status.code().is_some_and(|code| code < 2),
            "{output:?}"
        );
        let read = fs::read_to_string(&trace).expect("a trace");
        assert_eq!(
            read.lines()
                .filter(|line| line.starts_with("snapshot "))
                .count(),
            1,
            "{args:?}: {read}"
        );
    }
}

fn append_quoted_path(script: &mut Vec<u8>, path: &Path) {
    script.push(b'\'');
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte == b'\'' {
            // Close the quoted word, write one escaped apostrophe, and reopen it.
            script.extend_from_slice(b"'\\''");
        } else {
            script.push(byte);
        }
    }
    script.push(b'\'');
}

fn write_git_count_shim(shim: &Path, count: &Path, real: &Path) {
    let mut script = b"#!/bin/sh\nprintf 1 >> ".to_vec();
    append_quoted_path(&mut script, count);
    script.extend_from_slice(b"\nexec ");
    append_quoted_path(&mut script, real);
    script.extend_from_slice(b" \"$@\"\n");
    fs::write(shim, script).expect("write the git shim");
    fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).expect("chmod the git shim");
}

#[test]
fn the_git_count_shim_uses_literal_paths() {
    let fixture = Fixture::new();
    let count = fixture.root.join("owner's count");
    let real = fixture.root.join("owner's git");
    let shim = fixture.root.join("git");
    fs::write(&real, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").expect("write the fixture delegate");
    fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).expect("chmod the delegate");
    write_git_count_shim(&shim, &count, &real);

    let output = Command::new(&shim)
        .current_dir(&fixture.root)
        .args(["path with spaces", "owner's object"])
        .output()
        .expect("run the git shim");
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        output.stdout, b"path with spaces\nowner's object\n",
        "the shim did not forward arguments to the literal delegate path"
    );
    assert_eq!(fs::read(count).expect("read the literal count path"), b"1");
}

/// The Git processes `program ARGS` starts, counted by a `git` shim first on
/// `PATH`, as `git_count` in `test/test.sh` counts them.
fn git_processes(fixture: &Fixture, program: Program, args: &[&str]) -> usize {
    let shim = fixture.root.join("shim");
    let count = fixture.root.join("count");
    if !shim.exists() {
        let real = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
            .map(|directory| directory.join("git"))
            .find(|candidate| candidate.is_file())
            .expect("git is on PATH");
        fs::create_dir(&shim).expect("create the shim directory");
        write_git_count_shim(&shim.join("git"), &count, &real);
    }
    let _ = fs::remove_file(&count);
    let mut path = shim.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH"));
    let output = fixture.run_with(program, args, NOW, &[("PATH", Path::new(&path))]);
    assert!(
        output.status.code().is_some_and(|code| code < 2),
        "{program:?} {args:?}: {output:?}"
    );
    read_git_process_count(&count).unwrap_or_else(|error| {
        panic!(
            "cannot read Git process count at {}: {error}",
            count.display()
        )
    })
}

fn read_git_process_count(count: &Path) -> io::Result<usize> {
    match fs::read(count) {
        Ok(bytes) if bytes.is_empty() => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Git process count file is empty",
        )),
        Ok(bytes) => Ok(bytes.len()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

fn assert_git_process_budget(args: &[&str], preview: usize, reference: usize, budget: usize) {
    assert!(
        reference > 0 && preview <= reference && preview <= budget,
        "{args:?}: the preview starts {preview} Git processes, the reference starts {reference} Git processes, the budget is {budget}"
    );
}

#[test]
fn a_missing_git_process_count_means_zero() {
    let fixture = Fixture::new();
    let count = fixture.root.join("missing-count");
    assert_eq!(
        read_git_process_count(&count).expect("the count is absent"),
        0
    );
}

#[test]
fn a_present_empty_git_process_count_is_an_error() {
    let fixture = Fixture::new();
    let count = fixture.root.join("empty-count");
    fs::write(&count, "").expect("create an empty count file");
    read_git_process_count(&count).expect_err("a present empty file is invalid evidence");
}

#[test]
fn an_unreadable_git_process_count_is_an_error() {
    let fixture = Fixture::new();
    read_git_process_count(&fixture.root).expect_err("reading a directory is not a missing count");
}

#[test]
#[should_panic(expected = "the reference starts 0 Git processes")]
fn the_git_process_budget_rejects_a_zero_reference() {
    assert_git_process_budget(&["list"], 0, 0, 9);
}

/// `list`, `check` of three known paths, `show` and `sem show` start no more
/// Git processes than the reference does on the same store, and at most the
/// nine `test/test.sh` allows each of them (git-stunts/locks#284).
#[test]
fn read_commands_fit_the_git_process_budget() {
    const BUDGET: usize = 9;
    // An explicit store skips the Git configuration lookup that test.sh counts.
    let mut fixture = Fixture::new();
    fixture.use_default_store = true;
    seed_store(&fixture);
    let subject = fixture.subject();
    let relative_subject = subject.strip_prefix("/").expect("an absolute subject path");
    let default_store = fixture
        .root
        .join("home/.git-stunts/locks")
        .join(relative_subject);
    let authority = git(
        &[
            "--git-dir",
            default_store.to_str().expect("UTF-8 store"),
            "rev-parse",
            "--verify",
            "refs/locks/state",
        ],
        &subject,
        None,
        None,
    );
    assert!(
        authority.status.success(),
        "the default store must have a seeded state root: {authority:?}"
    );
    for args in [
        &["list"][..],
        &["check", "src/a.md", "fam/p.md", "dist/"],
        &["show", "--job", "live"],
        &["sem", "show", "gpu"],
    ] {
        let preview = git_processes(&fixture, Program::Preview, args);
        let reference = git_processes(&fixture, Program::Reference, args);
        assert_git_process_budget(args, preview, reference, BUDGET);
    }
}

// ------------------------------------------------------------------ edges

#[test]
fn check_distinguishes_the_exact_key_from_its_directory_key() {
    let fixture = Fixture::new();
    fixture.reference(
        &["claim", "--job", "prefix", "--holder", "pat", "tree/"],
        CLAIMED,
    );
    fixture.reference(
        &["claim", "--job", "exact", "--holder", "eli", "tree"],
        CLAIMED,
    );

    let answer = fixture.agree(&["check", "tree", "tree/", "tree/x"], NOW);
    assert_eq!(answer.exit, Some(1));
    assert!(answer.stderr.is_empty());
    let lines: Vec<_> = answer.stdout.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains(r#""path":"tree","state":"held""#));
    assert!(lines[0].contains(r#""job":"exact""#));
    assert!(!lines[0].contains(r#""via":"#));
    assert!(lines[1].contains(r#""path":"tree/","state":"held""#));
    assert!(lines[1].contains(r#""job":"prefix""#));
    assert!(!lines[1].contains(r#""via":"#));
    assert!(lines[2].contains(r#""job":"prefix","via":"tree/""#));
}

#[test]
fn check_reports_a_live_prefix_over_an_expired_exact_record() {
    let fixture = Fixture::new();
    fixture.reference(
        &[
            "claim", "--job", "exact", "--holder", "eli", "--ttl", "100", "old/x",
        ],
        CLAIMED,
    );
    fixture.reference(
        &["claim", "--job", "prefix", "--holder", "pat", "tree/"],
        NOW,
    );
    // Admission would evict the expired job if it already named tree/x.
    // Construct both records with their correct path index to pin the reader.
    let mut entries = fixture.entries();
    fixture.rewrite(&mut entries, "jobs/exact", ("old/x", "tree/x"));
    let exact = entries
        .remove(&fixture.path_entry("old/x"))
        .expect("the expired path's index entry");
    assert!(
        entries
            .insert(fixture.path_entry("tree/x"), exact)
            .is_none()
    );
    fixture.publish(&entries);

    let answer = fixture.agree(&["check", "tree/x"], NOW);
    assert_eq!(answer.exit, Some(1));
    assert!(answer.stderr.is_empty());
    assert_eq!(answer.stdout.lines().count(), 1);
    assert!(answer.stdout.contains(r#""path":"tree/x","state":"held""#));
    assert!(answer.stdout.contains(r#""job":"prefix","via":"tree/""#));
}

#[test]
fn list_no_init_reads_present_stores_without_writing() {
    let fixture = Fixture::new();
    fixture.reference(&["store"], NOW);
    let empty = fixture.agree(&["list", "--no-init"], NOW);
    assert_eq!(
        (empty.exit, empty.stdout.as_str(), empty.stderr.as_str()),
        (Some(0), "", "")
    );

    let fixture = fixture_store();
    assert_eq!(
        fixture.agree(&["list", "--no-init"], NOW),
        fixture.agree(&["list"], NOW),
    );
}

#[test]
fn read_and_maintenance_report_the_selected_missing_store_without_creating_it() {
    let fixture = Fixture::new();
    let parent = fixture.root.join("absent stores");
    let store = parent.join("store.git");
    let expected = Answer {
        exit: Some(1),
        stdout: String::new(),
        stderr: format!(
            "{{\"event\":\"store-missing\",\"store\":\"{}\"}}\n",
            store.display()
        ),
    };
    for args in [["list", "--no-init"], ["gc", "--offline"]] {
        for program in [Program::Reference, Program::Preview] {
            let output = fixture.run_with(program, &args, NOW, &[("GIT_LOCKS_STORE", &store)]);
            assert_eq!(
                Answer::from_output(output),
                expected,
                "{program:?} {args:?}"
            );
            assert!(
                !parent.exists(),
                "{program:?} {args:?} created the store parent"
            );
        }
    }
}

#[test]
fn list_no_init_reports_unusable_store_paths_without_creating_them() {
    let fixture = Fixture::new();
    let file = fixture.root.join("file");
    fs::write(&file, b"ordinary file").expect("create a regular file");
    let missing = fixture.root.join("missing");
    let through_file = file.join("store");
    let overlong = "a".repeat(300);
    // A probe can name the overlong component beneath the nearest existing
    // ancestor, without the intermediate directories that do not exist.
    for (path, subject, cause) in [
        (
            through_file.clone(),
            through_file.to_str().expect("UTF-8 path"),
            "Not a directory",
        ),
        (missing.join(&overlong), &overlong, "File name too long"),
    ] {
        for program in [Program::Reference, Program::Preview] {
            let output = fixture.run_with(
                program,
                &["list", "--no-init"],
                NOW,
                &[("GIT_LOCKS_STORE", &path)],
            );
            let answer = Answer::from_output(output);
            assert_eq!(answer.exit, Some(2), "{program:?} {path:?}: {answer:?}");
            assert!(answer.stdout.is_empty(), "{program:?} {answer:?}");
            assert_eq!(
                answer.reason(),
                Some("store-read"),
                "{program:?} {answer:?}"
            );
            assert!(answer.stderr.contains(cause), "{program:?} {answer:?}");
            assert!(
                answer.stderr.contains(subject),
                "{program:?}: {answer:?} did not name {subject:?}"
            );
            assert!(!missing.exists(), "{program:?} {path:?}");
            assert_eq!(
                fs::read(&file).expect("read regular file"),
                b"ordinary file"
            );
        }
    }
}

#[test]
fn empty_and_semaphore_only_stores_answer_alike() {
    let fixture = Fixture::new();
    fixture.reference(&["store"], NOW);
    let reads: [&[&str]; 4] = [
        &["check", "a.md", "dir/"],
        &["list"],
        &["show", "--job", "a"],
        &["ttl", "--job", "a"],
    ];
    for args in reads {
        fixture.agree(args, NOW);
    }
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"], NOW);
    fixture.reference(
        &[
            "sem", "acquire", "gpu", "--job", "w", "--holder", "h", "--ttl", "10",
        ],
        NOW,
    );
    for args in reads.iter().chain([&["show", "--job", "w"][..]].iter()) {
        fixture.agree(args, NOW);
    }
    assert_eq!(fixture.agree(&["list"], NOW).stdout, "");
}

/// A missing store is created first, as the reference creates it.
#[test]
fn a_missing_store_is_created_and_read_alike() {
    for args in [
        &["check", "a.md"][..],
        &["list"],
        &["show", "--job", "a"],
        &["ttl", "--job", "a"],
    ] {
        let answers: Vec<Answer> = [Program::Reference, Program::Preview]
            .into_iter()
            .map(|program| {
                let fixture = Fixture::new();
                let output = fixture.run(program, args, NOW);
                assert!(
                    fixture.store().join("HEAD").is_file(),
                    "{program:?} {args:?}"
                );
                Answer {
                    exit: output.status.code(),
                    stdout: String::from_utf8(output.stdout).expect("UTF-8"),
                    stderr: String::from_utf8(output.stderr).expect("UTF-8"),
                }
            })
            .collect();
        assert_eq!(answers[1], answers[0], "{args:?}");
    }
}

/// An invalid path is refused before any store is selected or created, and
/// before any line for the valid paths before it.
#[test]
fn an_invalid_path_is_refused_before_the_store() {
    let args = &["check", "free.md", "/abs"];
    for program in [Program::Reference, Program::Preview] {
        let fixture = Fixture::new();
        let without_store = Answer::from_output(fixture.run(program, args, NOW));
        assert!(!fixture.store().exists(), "{program:?} created the store");
        fixture.reference(
            &["claim", "--job", "existing", "--holder", "alice", "held.md"],
            NOW,
        );
        let with_store = fixture.answer(program, args, NOW);
        for answer in [without_store, with_store] {
            assert_eq!(
                (answer.exit, answer.stdout.as_str(), answer.reason()),
                (Some(2), "", Some("usage")),
                "{program:?}: {answer:?}"
            );
            assert!(answer.stderr.contains("/abs"), "{program:?}: {answer:?}");
        }
    }
}

// ------------------------------------------------- test/store-integrity.py

const INTEGRITY_NOW: u64 = 100;

/// `setup` of `test/store-integrity.py`.
fn integrity_store() -> (Fixture, BTreeMap<String, String>) {
    let fixture = Fixture::new();
    for args in [
        &[
            "claim", "--job", "a", "--holder", "alice", "--ttl", "60", "src/a.md",
        ][..],
        &[
            "claim", "--job", "b", "--holder", "alice", "--parent", "a", "--ttl", "60", "src/b.md",
        ],
        &["sem", "create", "gpu", "--capacity", "2"],
        &[
            "sem", "acquire", "gpu", "--job", "s1", "--holder", "alice", "--ttl", "60",
        ],
        &[
            "sem", "acquire", "gpu", "--job", "s2", "--holder", "bob", "--ttl", "60",
        ],
    ] {
        fixture.reference(args, INTEGRITY_NOW);
    }
    let entries = fixture.entries();
    (fixture, entries)
}

/// `corrupt` of `test/store-integrity.py`, plus a record that does not
/// decode.
fn corrupt(fixture: &Fixture, entries: &mut BTreeMap<String, String>, mode: &str) {
    let pa = fixture.path_entry("src/a.md");
    match mode {
        "missing-path" => {
            entries.remove(&pa);
        }
        "wrong-path" => {
            let b = entries["jobs/b"].clone();
            entries.insert(pa, b);
        }
        "orphan-path" => {
            entries.remove("jobs/b");
        }
        "stray-path" => {
            let b = entries["jobs/b"].clone();
            entries.insert(format!("paths/{}", "f".repeat(40)), b);
        }
        "missing-parent" => fixture.rewrite(entries, "jobs/b", ("parent: a", "parent: absent")),
        "parent-holder" => fixture.rewrite(entries, "jobs/b", ("holder: alice", "holder: bob")),
        "family-cycle" => fixture.rewrite(
            entries,
            "jobs/a",
            ("holder: alice", "holder: alice\nparent: b"),
        ),
        "missing-meta" => {
            entries.remove("sem/gpu/meta");
        }
        "missing-gen" => {
            entries.remove("sem/gpu/gen");
        }
        "over-capacity" => {
            fixture.rewrite(entries, "sem/gpu/meta", ("capacity: 2", "capacity: 1"));
        }
        "prefix-overlap" => {
            fixture.rewrite(entries, "jobs/a", ("src/a.md", "src/"));
            entries.remove(&pa);
            let a = entries["jobs/a"].clone();
            entries.insert(fixture.path_entry("src/"), a);
        }
        "unknown-entry" => {
            let a = entries["jobs/a"].clone();
            entries.insert("future/authority".to_owned(), a);
        }
        "undecodable" => {
            let bad = fixture.blob(b"not a lock record\n");
            let a = entries["jobs/a"].clone();
            for oid in entries.values_mut() {
                if *oid == a {
                    oid.clone_from(&bad);
                }
            }
        }
        _ => unreachable!("{mode}"),
    }
}

#[test]
fn the_first_invalid_root_diagnostic_identifies_a_real_violation() {
    let (fixture, mut entries) = integrity_store();
    fixture.rewrite(
        &mut entries,
        "jobs/a",
        ("holder: alice", "holder: alice\nparent: absent-a"),
    );
    fixture.rewrite(&mut entries, "jobs/b", ("parent: a", "parent: absent-b"));
    fixture.publish(&entries);

    for program in [Program::Reference, Program::Preview] {
        let answer = fixture.answer(program, &["list"], INTEGRITY_NOW);
        assert_eq!(
            (answer.exit, answer.stdout.as_str(), answer.reason()),
            (Some(2), "", Some("store-read")),
            "{program:?}: {answer:?}"
        );
        assert!(
            [
                "job a: missing parent absent-a",
                "job b: missing parent absent-b"
            ]
            .iter()
            .any(|violation| answer.stderr.contains(violation)),
            "{program:?}: {answer:?} did not identify either missing parent"
        );
    }
}

#[test]
fn damaged_stores_are_store_read_errors_with_nothing_free_or_held() {
    for mode in [
        "missing-path",
        "wrong-path",
        "orphan-path",
        "stray-path",
        "missing-parent",
        "parent-holder",
        "family-cycle",
        "missing-meta",
        "missing-gen",
        "over-capacity",
        "prefix-overlap",
        "unknown-entry",
        "undecodable",
    ] {
        let (fixture, mut entries) = integrity_store();
        corrupt(&fixture, &mut entries, mode);
        fixture.publish(&entries);
        for args in [
            &["check", "src/a.md", "unrelated.md"][..],
            &["list"],
            &["show", "--job", "a"],
            &["ttl", "--job", "a"],
        ] {
            for program in [Program::Reference, Program::Preview] {
                let answer = fixture.answer(program, args, INTEGRITY_NOW);
                assert_eq!(
                    (answer.exit, answer.stdout.as_str(), answer.reason()),
                    (Some(2), "", Some("store-read")),
                    "{mode}: {program:?} {args:?}: {answer:?}"
                );
            }
        }
    }
}

#[test]
fn invalid_snapshots_do_not_emit_a_validated_read_trace() {
    for mode in ["undecodable", "missing-meta"] {
        let (fixture, mut entries) = integrity_store();
        corrupt(&fixture, &mut entries, mode);
        fixture.publish(&entries);
        for program in [Program::Reference, Program::Preview] {
            let trace = fixture.root.join(format!("{program:?}.trace"));
            let output = fixture.run_with(
                program,
                &["list"],
                INTEGRITY_NOW,
                &[("GIT_LOCKS_TRACE", &trace)],
            );
            assert_eq!(
                output.status.code(),
                Some(2),
                "{mode} {program:?}: {output:?}"
            );
            assert!(output.stdout.is_empty(), "{mode} {program:?}: {output:?}");
            let events = match fs::read_to_string(trace) {
                Ok(events) => events,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => panic!("{mode} {program:?} could not read the trace: {error}"),
            };
            assert!(
                !events.lines().any(|line| line.starts_with("snapshot ")),
                "{mode} {program:?} traced a rejected snapshot: {events}"
            );
        }
    }
}

// --------------------------------------------------------------- generated

/// Seeded random stores: claims of random paths (prefixes, children of
/// earlier jobs, notes) at random clocks, some refused, then every read at
/// clocks around their expiries must agree.
#[test]
fn random_stores_answer_alike() {
    const POOL: [&str; 10] = [
        "a/", "a/b.md", "a/c/", "a/c/d.md", "b.md", "b/", "c/*", "c/x", "d/e/f/", "d/e/f/g",
    ];
    let mut random = Bytes(0x0136_0136_0136);
    for round in 0..6 {
        let fixture = Fixture::new();
        fixture.reference(&["store"], CLAIMED);
        let mut jobs: Vec<String> = Vec::new();
        for number in 0..6 {
            let job = format!("j{number}");
            let at = (CLAIMED + 10 * u64::try_from(random.below(5)).expect("small")).to_string();
            let ttl = (1 + 10 * random.below(6)).to_string();
            let mut args = vec!["claim", "--job", &job, "--holder", "h", "--ttl", &ttl];
            let parent;
            if !jobs.is_empty() && random.below(3) == 0 {
                parent = jobs[random.below(jobs.len())].clone();
                args.extend(["--parent", &parent]);
            }
            if random.below(2) == 0 {
                args.extend(["--note", "n"]);
            }
            for _ in 0..=random.below(2) {
                args.push(POOL[random.below(POOL.len())]);
            }
            let output = fixture.run(Program::Reference, &args, at.parse().expect("clock"));
            // A refusal (exit 1) is part of the model; a setup error is not.
            assert!(
                matches!(output.status.code(), Some(0 | 1)),
                "{args:?}: {output:?}"
            );
            if output.status.success() {
                jobs.push(job);
            }
        }
        for now in [CLAIMED + 21, CLAIMED + 40, CLAIMED + 61] {
            let mut check = vec!["check"];
            check.extend(POOL);
            fixture.agree(&check, now);
            fixture.agree(&["list"], now);
            for job in &jobs {
                fixture.agree(&["show", "--job", job], now);
                fixture.agree(&["ttl", "--job", job], now);
            }
        }
        eprintln!("round {round}: {} jobs", jobs.len());
    }
}
