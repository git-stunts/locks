//! `git-locks-preview doctor` beside the Bash reference `bin/git-locks doctor`
//! (git-stunts/locks#135). Each case builds a store through the reference,
//! damages it with plain Git or filesystem operations, and runs both
//! implementations' `doctor` on the same store. They must print the same set
//! of `finding` lines, the same `doctor` line (basis, checks, hook policy,
//! operational observations and verdict) and exit with the same status, and
//! neither may change the `refs/locks/state` OID or the store's objects.
//! Registered differences in `docs/contract.md` assert each report separately.
//!
//! The corruption fixtures are those of `test/store-integrity.py` and
//! `test/doctor-findings.py`, the operational ones those of
//! `test/doctor-operational.py` (git-stunts/locks#75) plus a configured
//! `core.hooksPath`; the edges are an empty store, a store holding only
//! expired records, undecodable records whose dependent findings are
//! suppressed, and unreadable stores (exit 2, never healthy). A seeded
//! generator then damages fixture roots at random and compares again. The
//! liveness boundary test shows that `doctor` and a writer decide expiry
//! equality the same way at the same clock. Every clock is `GIT_LOCKS_NOW`;
//! no test sleeps or measures time.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for directory in [".", "objects", "refs", "refs/locks"] {
            let path = self.store().join(directory);
            if path.is_dir() {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// What both implementations' `doctor` printed.
#[derive(Debug, PartialEq, Eq)]
struct Doctor {
    exit: Option<i32>,
    /// The `finding` lines, sorted: the contract is the set.
    findings: Vec<String>,
    /// Every other stdout line, in order: the `doctor` line.
    summary: Vec<String>,
    /// The `reason` of a `store-read` or other error line on stderr.
    error: Option<String>,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-doctor-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        let fixture = Self { root };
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

    /// `program ARGS` in the subject at lease clock `now`.
    fn run(&self, program: Program, args: &[&str], now: u64) -> Output {
        self.command(program, args, now)
            .output()
            .expect("run a CLI")
    }

    fn command(&self, program: Program, args: &[&str], now: u64) -> Command {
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
            .env("GIT_LOCKS_NOW", now.to_string())
            .env("GIT_LOCKS_STORE", self.store())
            .args(args)
            .current_dir(self.subject())
            .stdin(Stdio::null());
        command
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

    /// One implementation's `doctor` at `now`, which must change nothing.
    fn doctor(&self, program: Program, now: u64) -> Doctor {
        self.read_doctor(self.command(program, &["doctor"], now), program)
    }

    fn read_doctor(&self, mut command: Command, program: Program) -> Doctor {
        let before = self.authority();
        let output = command.output().expect("run doctor");
        assert_eq!(
            self.authority(),
            before,
            "{program:?} doctor changed the root or wrote an object"
        );
        let stdout = String::from_utf8(output.stdout).expect("UTF-8 stdout");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
        let (mut findings, summary): (Vec<String>, Vec<String>) = stdout
            .lines()
            .map(str::to_owned)
            .partition(|line| line.starts_with("{\"event\":\"finding\","));
        findings.sort();
        let error = (!stderr.is_empty()).then(|| {
            let line = stderr.lines().next().unwrap_or_default();
            assert!(
                stderr.lines().count() == 1 && line.starts_with("{\"event\":\"error\""),
                "{program:?}: {stderr}"
            );
            line.split("\"reason\":\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or_default()
                .to_owned()
        });
        Doctor {
            exit: output.status.code(),
            findings,
            summary,
            error,
        }
    }

    /// Both implementations agree at `now`; the reference's report.
    fn agree(&self, case: &str, now: u64) -> Doctor {
        let reference = self.doctor(Program::Reference, now);
        let preview = self.doctor(Program::Preview, now);
        assert_eq!(preview, reference, "{case}");
        reference
    }
}

/// The fixture value of an unescaped string field on a finding line.
fn finding_field<'a>(line: &'a str, field: &str) -> &'a str {
    line.split_once(&format!("\"{field}\":\""))
        .and_then(|(_, rest)| rest.split('"').next())
        .expect("a finding field")
}

/// The checks of the finding lines in `doctor`, sorted.
fn checks(doctor: &Doctor) -> Vec<&str> {
    let mut checks: Vec<&str> = doctor
        .findings
        .iter()
        .map(|line| finding_field(line, "check"))
        .collect();
    checks.sort_unstable();
    checks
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

/// `corrupt` of `test/store-integrity.py`.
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
        _ => unreachable!("{mode}"),
    }
}

#[test]
fn integrity_corruptions_report_the_same_findings() {
    for (mode, expected) in [
        ("missing-path", &["path-ref-missing"][..]),
        ("wrong-path", &["path-ref-elsewhere", "path-ref-stray"]),
        ("orphan-path", &["path-ref-orphan"]),
        ("stray-path", &["path-ref-stray"]),
        ("missing-parent", &["parent-missing"]),
        ("parent-holder", &["parent-holder"]),
        ("family-cycle", &["family-cycle", "family-cycle"]),
        ("missing-meta", &["sem-meta"]),
        ("missing-gen", &["sem-gen"]),
        ("over-capacity", &["sem-capacity"]),
        ("prefix-overlap", &["path-overlap"]),
        ("unknown-entry", &["unknown-ref"]),
    ] {
        let (fixture, mut entries) = integrity_store();
        corrupt(&fixture, &mut entries, mode);
        fixture.publish(&entries);
        let report = fixture.agree(mode, INTEGRITY_NOW);
        assert_eq!(report.exit, Some(1), "{mode}: {report:?}");
        assert_eq!(checks(&report), expected, "{mode}: {report:?}");
        assert!(report.summary[0].contains(",\"healthy\":false,"), "{mode}");
    }
}

/// Passing time is not structural damage: an expired parent is reported
/// but an expired slot does not count against capacity.
#[test]
fn passing_time_is_not_structural_damage() {
    let (fixture, mut entries) = integrity_store();
    fixture.rewrite(&mut entries, "jobs/a", ("expires: 160", "expires: 100"));
    fixture.rewrite(&mut entries, "sem/gpu/meta", ("capacity: 2", "capacity: 1"));
    fixture.rewrite(
        &mut entries,
        "sem/gpu/slots/s1",
        ("expires: 160", "expires: 100"),
    );
    fixture.publish(&entries);
    let report = fixture.agree("expired records", INTEGRITY_NOW);
    assert_eq!(checks(&report), ["parent-expired"], "{report:?}");
}

// --------------------------------------------------- test/doctor-findings.py

/// One mode of `exercise` in `test/doctor-findings.py`; the expected checks.
fn findings_mode(fixture: &Fixture, mode: &str) -> Vec<&'static str> {
    for job in ["a", "b"] {
        let path = format!("{job}.md");
        fixture.reference(
            &[
                "claim", "--job", job, "--holder", "alice", "--ttl", "300", &path,
            ],
            1000,
        );
    }
    let mut entries = fixture.entries();
    let a_oid = entries["jobs/a"].clone();
    let a_record = format!(
        "{}\n",
        fixture.store_git(&["cat-file", "blob", &a_oid], None, None)
    );
    let mut expected = Vec::new();
    let damaged: Option<Vec<u8>> = match mode {
        "utf8" => {
            let mut bytes = a_record.clone().into_bytes();
            let at = a_record.find("holder: alice").expect("a holder") + "holder: ".len();
            bytes.splice(at..at + "alice".len(), [0xff]);
            Some(bytes)
        }
        "no-paths" => {
            let header = &a_record[..a_record.find("paths:\n").expect("paths")];
            Some(format!("{header}paths:\n").into_bytes())
        }
        "bad-time" => Some(
            a_record
                .replace("expires: ", "expires: invalid")
                .into_bytes(),
        ),
        "malformed" | "bad-alias" | "mixed" => Some(b"not a lock record\n".to_vec()),
        _ => None,
    };
    if let Some(damaged) = damaged {
        let bad = fixture.blob(&damaged);
        for oid in entries.values_mut() {
            if *oid == a_oid {
                oid.clone_from(&bad);
            }
        }
        expected.push("record-decodes");
        if mode == "bad-alias" {
            entries.insert("jobs/alias".to_owned(), bad);
            expected.push("record-decodes");
        }
    }
    if matches!(mode, "stray" | "mixed") {
        let b = entries["jobs/b"].clone();
        entries.insert(fixture.path_entry("unlisted.md"), b);
        expected.push("path-ref-stray");
    }
    if mode == "orphan" {
        entries.remove("jobs/a");
        expected.push("path-ref-orphan");
    }
    if mode == "mixed" {
        let gone = fixture.blob(a_record.replace("job: a", "job: gone").as_bytes());
        entries.insert(fixture.path_entry("orphan.md"), gone);
        expected.push("path-ref-orphan");
    }
    if mode == "valid-alias" {
        entries.insert("jobs/alias".to_owned(), a_oid);
        expected.push("job-ref-name");
    }
    fixture.publish(&entries);
    expected.sort_unstable();
    expected
}

#[test]
fn undecodable_and_index_findings_match() {
    for mode in [
        "healthy",
        "malformed",
        "utf8",
        "no-paths",
        "bad-time",
        "bad-alias",
        "stray",
        "orphan",
        "mixed",
        "valid-alias",
    ] {
        let fixture = Fixture::new();
        let expected = findings_mode(&fixture, mode);
        let report = fixture.agree(mode, 1000);
        assert_eq!(checks(&report), expected, "{mode}: {report:?}");
        assert_eq!(report.exit, Some(i32::from(!expected.is_empty())), "{mode}");
        assert!(report.summary[0].contains(",\"operational\":[]}"), "{mode}");
    }
}

/// The tree of `(entry, blob)` rows, built with `git mktree`: an index cannot
/// hold an entry that is both a blob and a directory.
fn mktree(fixture: &Fixture, rows: &[(&str, String)]) -> String {
    let mut input = String::new();
    let mut directories: BTreeMap<&str, Vec<(&str, String)>> = BTreeMap::new();
    for (name, oid) in rows {
        match name.split_once('/') {
            None => writeln!(input, "100644 blob {oid}\t{name}").expect("write to a String"),
            Some((head, tail)) => directories
                .entry(head)
                .or_default()
                .push((tail, oid.clone())),
        }
    }
    for (head, inner) in &directories {
        let tree = mktree(fixture, inner);
        writeln!(input, "040000 tree {tree}\t{head}").expect("write to a String");
    }
    fixture.store_git(&["mktree"], None, Some(input.as_bytes()))
}

/// A bare `sem/` case's name, its `(entry, record)` rows, the expected doctor
/// (check, subject) pairs and the reference detail for a semaphore relation refusal from `list`.
type BareCase = (
    &'static str,
    Vec<(&'static str, String)>,
    &'static [(&'static str, &'static str)],
    Option<&'static str>,
);

/// Mirrors `BARE_SEM_CASES` in `test/doctor-findings.py`.
fn bare_cases() -> [BareCase; 6] {
    let meta = |name: &str| {
        format!("schema: git-locks-sem/1\nsemaphore: {name}\ncapacity: 1\ncreated: 1\n")
    };
    let generation = || "generation 1 1 1\n".to_owned();
    [
        (
            "bare-meta-beside-gen",
            vec![("sem/meta", meta("meta")), ("sem/meta/gen", generation())],
            &[("sem-meta", "meta")],
            Some("semaphore meta: missing capacity metadata"),
        ),
        (
            "bare-gen-beside-meta",
            vec![("sem/gen", generation()), ("sem/gen/meta", meta("gen"))],
            &[("sem-gen", "gen")],
            Some("semaphore gen: missing generation"),
        ),
        (
            "bare-meta-alone",
            vec![("sem/meta", meta("meta"))],
            &[("sem-gen", "meta"), ("sem-meta", "meta")],
            Some("semaphore meta: missing capacity metadata"),
        ),
        (
            "bare-meta-undecodable",
            vec![
                ("sem/meta", "not a semaphore record\n".to_owned()),
                ("sem/meta/meta", meta("meta")),
                ("sem/meta/gen", generation()),
            ],
            &[("sem-record", "meta")],
            None,
        ),
        (
            "bare-meta-misnamed",
            vec![
                ("sem/meta", meta("other")),
                ("sem/meta/meta", meta("meta")),
                ("sem/meta/gen", generation()),
            ],
            &[("sem-record", "meta")],
            None,
        ),
        (
            "nested-meta-and-gen",
            vec![
                ("sem/meta/meta", meta("meta")),
                ("sem/meta/gen", generation()),
            ],
            &[],
            None,
        ),
    ]
}

fn diagnostic_matches(kind: &str, line: &str) -> bool {
    let output = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test"))
        .args(["-c", "import sys; from doctor_diagnostic import matches; sys.exit(0 if matches(*sys.argv[1:]) else 3)"])
        .args([kind, line])
        .output()
        .expect("run Doctor diagnostic check");
    match output.status.code() {
        Some(0) => true,
        Some(3) => false,
        _ => panic!("Doctor diagnostic check failed: {output:?}"),
    }
}

#[test]
fn store_read_record_controls() {
    for (line, expected) in [
        (
            r#"{"reason":"store-read","detail":"fixture","event":"error"}"#,
            true,
        ),
        (r#"{"event":"error","reason":"store-read","#, false),
        (
            r#"{"event":"error","reason":"store-read","detail":"fixture"} extra"#,
            false,
        ),
        (
            r#"{"event":"error","reason":"other","detail":"fixture"}"#,
            false,
        ),
    ] {
        assert_eq!(diagnostic_matches("store-read", line), expected, "{line}");
    }
}

#[test]
fn misnamed_detail_controls() {
    for (line, expected) in [
        (r#"{"detail":"meta record names semaphore other"}"#, true),
        (r#"{"detail":"meta record names semaphore [other]"}"#, true),
        (
            r#"{"detail":"another other_2 other-two other.name"}"#,
            false,
        ),
        (r#"{"detail":"unreadable","unrelated":"'other'"}"#, false),
    ] {
        assert_eq!(diagnostic_matches("misnamed", line), expected, "{line}");
    }
}

/// Metadata and generation come only from `sem/<name>/meta` and
/// `sem/<name>/gen`. Doctor still decodes a bare `sem/meta` as a meta record.
#[test]
fn bare_semaphore_entries_report_the_same_findings() {
    let cases = bare_cases();
    for format in ["sha1", "sha256"] {
        for (name, rows, expected, list_detail) in &cases {
            let case = format!("{format} {name}");
            let fixture = Fixture::new();
            let store = fixture.store();
            let init = git(
                &[
                    "init",
                    "-q",
                    "--bare",
                    &format!("--object-format={format}"),
                    store.to_str().expect("UTF-8 store"),
                ],
                &fixture.root,
                None,
                None,
            );
            assert!(init.status.success(), "{case}: {init:?}");
            let rows: Vec<(&str, String)> = rows
                .iter()
                .map(|(name, record)| (*name, fixture.blob(record.as_bytes())))
                .collect();
            let tree = mktree(&fixture, &rows);
            fixture.store_git(&["update-ref", "refs/locks/state", &tree], None, None);
            let report = fixture.agree(&case, 1_000_000);
            let mut findings: Vec<_> = report
                .findings
                .iter()
                .map(|line| (finding_field(line, "check"), finding_field(line, "subject")))
                .collect();
            findings.sort_unstable();
            assert_eq!(findings, *expected, "{case}: {report:?}");
            if *name == "bare-meta-misnamed" {
                assert!(
                    diagnostic_matches("misnamed", &report.findings[0]),
                    "{case}: {report:?}"
                );
            }
            assert_eq!(report.exit, Some(i32::from(!expected.is_empty())), "{case}");
            let authority = fixture.authority();
            let refused = !expected.is_empty();
            for program in [Program::Reference, Program::Preview] {
                let result = fixture.run(program, &["list"], 1_000_000);
                assert_eq!(
                    result.status.code(),
                    Some(if refused { 2 } else { 0 }),
                    "{case} {program:?}"
                );
                assert!(result.stdout.is_empty(), "{case} {program:?}");
                if let Some(detail) = list_detail {
                    let line = format!(
                        "{{\"event\":\"error\",\"reason\":\"store-read\",\"detail\":\"{detail}\"}}\n"
                    );
                    assert_eq!(result.stderr, line.as_bytes(), "{case} {program:?}");
                } else if refused {
                    let stderr = String::from_utf8(result.stderr).expect("UTF-8 stderr");
                    assert_eq!(stderr.lines().count(), 1, "{case} {program:?}: {stderr}");
                    assert!(
                        diagnostic_matches("store-read", &stderr),
                        "{case} {program:?}: {stderr}"
                    );
                } else {
                    assert!(result.stderr.is_empty(), "{case} {program:?}");
                }
                assert_eq!(fixture.authority(), authority, "{case} {program:?}");
            }
        }
    }
}

// ------------------------------------------------ test/doctor-operational.py

const OPERATIONAL_NOW: u64 = 1000;

fn operational_store() -> Fixture {
    let fixture = Fixture::new();
    fixture.reference(
        &[
            "claim", "--job", "a", "--holder", "alice", "--ttl", "300", "a.md",
        ],
        OPERATIONAL_NOW,
    );
    fixture.reference(
        &["sem", "create", "gpu", "--capacity", "1"],
        OPERATIONAL_NOW,
    );
    fixture
}

/// The `operational` array of the reference's `doctor` line.
fn operational(report: &Doctor) -> &str {
    let line = &report.summary[0];
    &line[line
        .find(",\"operational\":")
        .expect("an operational field")..]
}

#[test]
fn lock_files_are_observed_and_kept() {
    for (subject, link) in [
        ("refs/locks/state.lock", false),
        ("packed-refs.lock", false),
        ("refs/locks/state.lock", true),
    ] {
        let fixture = operational_store();
        let lock = fixture.store().join(subject);
        if link {
            std::os::unix::fs::symlink(fixture.root.join("nowhere"), &lock).expect("link");
        } else {
            fs::write(&lock, b"left behind\n").expect("write the lock file");
        }
        let report = fixture.agree(subject, OPERATIONAL_NOW);
        assert_eq!(report.exit, Some(0), "{report:?}");
        assert!(
            operational(&report).contains(&format!(
                "\"check\":\"lock-file\",\"subject\":\"{subject}\""
            )),
            "{report:?}"
        );
        assert!(fs::symlink_metadata(&lock).is_ok(), "the lock file is kept");
    }
}

#[test]
fn packed_refs_and_healthy_stores_have_no_observation() {
    let fixture = operational_store();
    let report = fixture.agree("healthy", OPERATIONAL_NOW);
    assert_eq!(operational(&report), ",\"operational\":[]}");
    fixture.store_git(&["pack-refs", "--all"], None, None);
    assert!(!fixture.store().join("refs/locks/state").exists());
    let report = fixture.agree("packed", OPERATIONAL_NOW);
    assert_eq!(operational(&report), ",\"operational\":[]}");
}

/// Both implementations agree under root. An unprivileged caller must also
/// see the read-only directory named in an inferred access observation.
#[test]
fn read_only_directories_are_inferred_access_observations() {
    let uid = Command::new("id").arg("-u").output().expect("run id -u");
    assert!(uid.status.success(), "{uid:?}");
    let root = uid.stdout.trim_ascii() == b"0";
    for subject in ["objects", "objects/ab", "refs", "refs/locks", "."] {
        let fixture = operational_store();
        let directory = fixture.store().join(subject);
        fs::create_dir_all(&directory).expect("create directory fixture");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555)).expect("chmod");
        let report = fixture.agree(subject, OPERATIONAL_NOW);
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert_eq!(report.exit, Some(0), "{subject}: {report:?}");
        if !root {
            let access = format!("\"check\":\"access\",\"subject\":\"{subject}\",");
            assert!(
                operational(&report).split("},{").any(|observation| {
                    observation.contains(&access) && observation.contains("\"basis\":\"inferred\"")
                }),
                "{subject}: {report:?}"
            );
        }
    }
}

#[test]
fn executable_hooks_are_observed_and_not_run() {
    let fixture = operational_store();
    let marker = fixture.root.join("hook-ran");
    let hooks = fixture.store().join("hooks");
    fs::create_dir_all(&hooks).expect("hooks");
    let script = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    for (hook, mode) in [
        ("reference-transaction", 0o755),
        ("post-index-change", 0o644),
    ] {
        fs::write(hooks.join(hook), &script).expect("hook");
        fs::set_permissions(hooks.join(hook), fs::Permissions::from_mode(mode)).expect("chmod");
    }
    let report = fixture.agree("default hooks", OPERATIONAL_NOW);
    assert!(
        report.summary[0].contains("\"executables\":[\"reference-transaction\"]"),
        "{report:?}"
    );
    // A configured hook directory is reported as configured and searched.
    let elsewhere = fixture.root.join("elsewhere hooks");
    fs::create_dir_all(&elsewhere).expect("hooks");
    fs::write(elsewhere.join("post-index-change"), &script).expect("hook");
    fs::set_permissions(
        elsewhere.join("post-index-change"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("chmod");
    fixture.store_git(
        &[
            "config",
            "core.hooksPath",
            elsewhere.to_str().expect("UTF-8"),
        ],
        None,
        None,
    );
    let report = fixture.agree("configured hooks", OPERATIONAL_NOW);
    assert!(
        report.summary[0].contains("\"executables\":[\"post-index-change\"]")
            && report.summary[0].contains("\"configured_path\":\""),
        "{report:?}"
    );
    assert!(!marker.exists(), "doctor ran a hook");
}

#[test]
fn hook_config_stderr_is_a_registered_difference() {
    let fixture = operational_store();
    fixture.store_git(
        &["config", "core.hooksPath", "doctor-test-hooks"],
        None,
        None,
    );
    let shim = fixture.root.join("git-shim");
    fs::create_dir(&shim).expect("create Git shim directory");
    let git = shim.join("git");
    fs::write(
        &git,
        r#"#!/bin/sh
if [ "$#" -eq 5 ] && [ "$2" = config ] && [ "$3" = --path ] &&
   [ "$4" = --get ] && [ "$5" = core.hooksPath ]; then
    PATH="$DOCTOR_REAL_PATH" git "$@" || exit "$?"
    printf '%s\n' 'doctor config warning' >&2
    exit 0
fi
PATH="$DOCTOR_REAL_PATH" exec git "$@"
"#,
    )
    .expect("write Git shim");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("make Git shim executable");
    let original_path = std::env::var_os("PATH").expect("PATH");
    let path =
        std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&original_path)))
            .expect("prepend Git shim");
    for (program, configured) in [
        (
            Program::Reference,
            r"doctor-test-hooks\ndoctor config warning",
        ),
        (Program::Preview, "doctor-test-hooks"),
    ] {
        let mut command = fixture.command(program, &["doctor"], OPERATIONAL_NOW);
        command
            .env("PATH", &path)
            .env("DOCTOR_REAL_PATH", &original_path);
        let report = fixture.read_doctor(command, program);
        assert_eq!((report.exit, report.error.as_deref()), (Some(0), None));
        assert!(report.findings.is_empty(), "{program:?}: {report:?}");
        assert!(
            report.summary[0].contains(&format!("\"configured_path\":\"{configured}\",")),
            "{program:?} configured_path: {report:?}"
        );
    }
}

#[test]
fn an_undecodable_record_is_reported_alone_beside_an_observation() {
    let fixture = operational_store();
    let mut entries = fixture.entries();
    let bad = fixture.blob(b"not a lock record\n");
    let a = entries["jobs/a"].clone();
    for oid in entries.values_mut() {
        if *oid == a {
            oid.clone_from(&bad);
        }
    }
    fixture.publish(&entries);
    fs::write(fixture.store().join("packed-refs.lock"), b"left behind\n").expect("lock");
    let report = fixture.agree("undecodable", OPERATIONAL_NOW);
    assert_eq!(checks(&report), ["record-decodes"], "{report:?}");
    assert!(operational(&report).contains("\"check\":\"lock-file\""));
}

// ------------------------------------------------------------------ edges

#[test]
fn an_empty_store_and_an_expired_store_are_healthy() {
    let fixture = Fixture::new();
    fixture.reference(&["store"], 1000);
    let report = fixture.agree("empty", 1000);
    assert_eq!((report.exit, report.findings.len()), (Some(0), 0));
    assert!(report.summary[0].contains("\"basis\":{\"refs\":0,\"records\":0,\"now\":1000}"));
    fixture.reference(
        &[
            "claim", "--job", "a", "--holder", "h", "--ttl", "10", "dir/", "x.md",
        ],
        1000,
    );
    fixture.reference(&["sem", "create", "s", "--capacity", "1"], 1000);
    fixture.reference(
        &[
            "sem", "acquire", "s", "--job", "w", "--holder", "h", "--ttl", "10",
        ],
        1000,
    );
    // Once `a` expires, `b` may hold a path under its directory key.
    fixture.reference(
        &[
            "claim", "--job", "b", "--holder", "i", "--ttl", "5", "dir/b.md",
        ],
        1010,
    );
    let report = fixture.agree("only expired records", 1015);
    assert_eq!((report.exit, report.findings.len()), (Some(0), 0));
}

/// Findings that only restate a record that did not decode are suppressed:
/// the child of an undecodable parent, the path entries of an undecodable
/// job, and the capacity of a semaphore whose metadata does not decode.
#[test]
fn findings_that_depend_on_an_undecodable_record_are_suppressed() {
    let (fixture, mut entries) = integrity_store();
    let bad = fixture.blob(b"not a record\n");
    // Job a's own path entry keeps its old record, which no job names now.
    entries.insert("jobs/a".to_owned(), bad.clone());
    entries.insert("sem/gpu/meta".to_owned(), bad.clone());
    entries.insert("sem/gpu/slots/s2".to_owned(), bad.clone());
    // A path entry that does not decode is still the path's entry, and job
    // a's entry names its record, so it is no orphan.
    entries.insert(fixture.path_entry("src/b.md"), bad);
    fixture.publish(&entries);
    let report = fixture.agree("undecodable dependencies", INTEGRITY_NOW);
    assert_eq!(
        checks(&report),
        [
            "path-ref-elsewhere",
            "path-ref-orphan",
            "record-decodes",
            "sem-record",
            "sem-record",
        ],
        "{report:?}"
    );
}

#[test]
fn cycles_through_undecodable_records_are_a_registered_difference() {
    let (fixture, _) = integrity_store();
    fixture.reference(
        &[
            "claim", "--job", "c", "--holder", "alice", "--parent", "b", "--ttl", "60", "src/c.md",
        ],
        INTEGRITY_NOW,
    );
    let mut entries = fixture.entries();
    fixture.rewrite(
        &mut entries,
        "jobs/a",
        ("holder: alice", "holder: alice\nparent: c"),
    );
    fixture.publish(&entries);
    let decoded = fixture.agree("cycle through decoded records", INTEGRITY_NOW);
    assert_eq!(checks(&decoded), ["family-cycle"; 3], "{decoded:?}");

    fixture.rewrite(&mut entries, "jobs/c", ("holder: alice", "holder: "));
    fixture.publish(&entries);
    let reference = fixture.doctor(Program::Reference, INTEGRITY_NOW);
    let preview = fixture.doctor(Program::Preview, INTEGRITY_NOW);
    for report in [&reference, &preview] {
        assert_eq!(
            (report.exit, report.error.as_deref()),
            (Some(1), None),
            "{report:?}"
        );
        assert!(
            report.summary[0].contains("\"healthy\":false"),
            "{report:?}"
        );
    }
    assert_eq!(
        checks(&reference),
        ["family-cycle", "record-decodes"],
        "{reference:?}"
    );
    assert_eq!(checks(&preview), ["record-decodes"], "{preview:?}");
    assert!(reference.findings[0].contains("\"check\":\"family-cycle\",\"subject\":\"b\""));
    assert_eq!(reference.findings[1], preview.findings[0]);
    assert!(preview.findings[0].contains("\"check\":\"record-decodes\",\"subject\":\"c\""));
    assert!(preview.findings[0].contains("invalid holder"));
}

#[test]
fn an_unreadable_store_is_an_error_never_healthy() {
    let fixture = operational_store();
    let blob = fixture.blob(b"not a tree\n");
    fixture.store_git(&["update-ref", "refs/locks/state", &blob], None, None);
    let report = fixture.agree("non-tree root", OPERATIONAL_NOW);
    assert_eq!(
        (report.exit, report.error.as_deref(), report.summary.len()),
        (Some(2), Some("store-read"), 0),
        "{report:?}"
    );
    let fixture = operational_store();
    let root = fixture.store_git(&["rev-parse", "refs/locks/state"], None, None);
    fixture.store_git(&["update-ref", "refs/locks/jobs/legacy", &root], None, None);
    let report = fixture.agree("legacy refs beside the root", OPERATIONAL_NOW);
    assert_eq!(
        (report.exit, report.error.as_deref()),
        (Some(2), Some("store-read"))
    );
}

// ------------------------------------------------------------ the boundary

/// The liveness boundary is one predicate: at the clock equal to a parent's
/// expiry, a writer refuses a new child of it and `doctor` reports its
/// existing child's parent expired; one second earlier the writer admits the
/// child and `doctor` reports nothing. Moving the boundary in `is_live`
/// (treating equality as live) flips both, in both directions, because
/// `doctor` keeps no copy of it; `tests/relations.rs` refuses an expiry
/// comparison outside the predicates module.
#[test]
fn the_liveness_boundary_moves_a_writer_and_doctor_together() {
    const CLAIMED: u64 = 1000;
    const EXPIRES: u64 = CLAIMED + 60;
    let fixture = Fixture::new();
    fixture.reference(
        &[
            "claim", "--job", "p", "--holder", "h", "--ttl", "60", "p.md",
        ],
        CLAIMED,
    );
    fixture.reference(
        &[
            "claim", "--job", "c", "--holder", "h", "--parent", "p", "--ttl", "600", "c.md",
        ],
        CLAIMED,
    );
    let child = [
        "claim", "--job", "d", "--holder", "h", "--parent", "p", "--ttl", "10", "d.md",
    ];
    // At equality: expired for both. Both sides are observed before either
    // is asserted, so a moved boundary reports the writer and `doctor`.
    let reference = fixture.doctor(Program::Reference, EXPIRES);
    let preview = fixture.doctor(Program::Preview, EXPIRES);
    let refusals: Vec<bool> = [Program::Preview, Program::Reference]
        .into_iter()
        .map(|program| {
            let refused = fixture.run(program, &child, EXPIRES);
            refused.status.code() == Some(1)
                && String::from_utf8_lossy(&refused.stderr).contains("\"reason\":\"parent\"")
        })
        .collect();
    let doctor_expired = checks(&preview) == ["parent-expired"] && preview == reference;
    assert!(
        doctor_expired && refusals == [true, true],
        "at expiry: preview doctor reports parent-expired as the reference does: \
         {doctor_expired}; preview and reference writers refuse the child: {refusals:?}"
    );
    // One second earlier: live for both.
    let report = fixture.agree("before expiry", EXPIRES - 1);
    assert!(report.findings.is_empty(), "{report:?}");
    let admitted = fixture.run(Program::Preview, &child, EXPIRES - 1);
    assert!(admitted.status.success(), "{admitted:?}");
    let report = fixture.agree("after the admitted child", EXPIRES - 1);
    assert!(report.findings.is_empty(), "{report:?}");
}

// --------------------------------------------------------------- generated

/// Seeded random damage of the integrity fixture's root: each round deletes
/// an entry, points an entry at another entry's record, or replaces a record
/// with bytes that do not decode, then both implementations must agree.
#[test]
fn random_corruptions_report_the_same_findings() {
    let mut random = Bytes(0x00D0_C70D_0135);
    for round in 0..16 {
        let (fixture, mut entries) = integrity_store();
        let garbage = fixture.blob(b"garbage\n");
        for _ in 0..=random.below(3) {
            let names: Vec<String> = entries.keys().cloned().collect();
            if names.is_empty() {
                break;
            }
            let name = &names[random.below(names.len())];
            match random.below(3) {
                0 => {
                    entries.remove(name);
                }
                1 => {
                    let other = entries[&names[random.below(names.len())]].clone();
                    entries.insert(name.clone(), other);
                }
                _ => {
                    entries.insert(name.clone(), garbage.clone());
                }
            }
        }
        fixture.publish(&entries);
        fixture.agree(&format!("round {round}: {entries:?}"), INTEGRITY_NOW);
    }
}
