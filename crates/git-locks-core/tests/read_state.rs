//! Reads real stores in both hash formats. Damaged-store cases mirror
//! `test/root-refs.py` and `test/state-coherence.py`; hostile environments and
//! hooks mirror `test/store-environment.py` and `test/store-hooks.py`. The
//! decoder's rejection table and the relationship table run through the Bash
//! reference here.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use git_locks_core::{
    After, ClaimRequest, Clock, Decision, Entry, ExtendDecision, ExtendRequest, GIT_BUDGET,
    ReadError, Record, STATE_REF, Snapshot, Store, Violation, decode, diagnose_relations,
    plan_claim, plan_extend, select_store, validate_relations,
};

mod support {
    pub mod claims;
    pub mod lifecycles;
    pub mod locks;
    pub mod rejections;
    pub mod relations;
    pub mod semaphores;
}
use support::claims::{CASES, Claim, NOW, TTL};
use support::lifecycles::{
    AcquisitionGuard, CASES as LIFECYCLE_CASES, Command as LifecycleCommand,
    RecordGuard as LifecycleRecordGuard,
};
use support::locks::{Lock, rows};
use support::rejections::REJECTIONS;
use support::relations::{RELATIONS, expand};
use support::semaphores::{
    CASES as SEM_CASES, Command as SemCommand, RecordGuard, Sem, TTL as SEM_TTL, masked,
    rows as sem_rows,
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
                std::env::temp_dir().join(format!("git-locks-core-{}-{n}", std::process::id()));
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
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One bare store, plus a subject repository for the Bash reference CLI.
struct Fixture {
    scratch: Scratch,
    store: PathBuf,
    format: &'static str,
}

impl Fixture {
    fn new(format: &'static str) -> Self {
        let scratch = Scratch::new();
        let store = scratch.0.join("store.git");
        let fixture = Self {
            scratch,
            store,
            format,
        };
        Self::git_at(
            &fixture.scratch.0,
            &[
                "init",
                "-q",
                "--bare",
                &format!("--object-format={format}"),
                "store.git",
            ],
        );
        Self::git_at(&fixture.scratch.0, &["init", "-q", "subject"]);
        fixture
    }

    fn base(&self) -> &Path {
        &self.scratch.0
    }

    fn oid_len(&self) -> usize {
        if self.format == "sha1" { 40 } else { 64 }
    }

    fn command(program: &str, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .envs(clean_environment())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(cwd);
        command
    }

    fn checked(output: Output, what: &str) -> Vec<u8> {
        assert!(
            output.status.success(),
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn git_at(cwd: &Path, args: &[&str]) -> Vec<u8> {
        Self::checked(
            Self::command("git", cwd)
                .args(args)
                .output()
                .expect("run git"),
            &format!("git {args:?}"),
        )
    }

    /// Plain Git on the store, for building fixtures and as the oracle.
    fn git(&self, args: &[&str]) -> Vec<u8> {
        let mut all = vec![format!("--git-dir={}", self.store.display())];
        all.extend(args.iter().map(ToString::to_string));
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        Self::git_at(self.base(), &all)
    }

    fn git_text(&self, args: &[&str]) -> String {
        String::from_utf8(self.git(args))
            .expect("UTF-8 git output")
            .trim_end()
            .to_owned()
    }

    fn git_input(&self, args: &[&str], input: &[u8]) -> String {
        use std::io::Write;
        let mut child = Self::command("git", self.base())
            .arg(format!("--git-dir={}", self.store.display()))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn git");
        // Write concurrently with reading: a large input can fill both pipes.
        let mut stdin = child.stdin.take().expect("stdin");
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output().expect("wait for git");
        writer
            .join()
            .expect("writer thread")
            .expect("write git input");
        String::from_utf8(Self::checked(output, &format!("git {args:?}")))
            .expect("UTF-8")
            .trim_end()
            .to_owned()
    }

    fn blob(&self, bytes: &[u8]) -> String {
        self.git_input(&["hash-object", "-w", "--stdin"], bytes)
    }

    /// `mktree -z` from (mode, type, oid, name) rows.
    fn tree(&self, rows: &[(&str, &str, &str, &[u8])], missing: bool) -> String {
        let mut input = Vec::new();
        for (mode, kind, oid, name) in rows {
            input.extend_from_slice(format!("{mode} {kind} {oid}\t").as_bytes());
            input.extend_from_slice(name);
            input.push(0);
        }
        let args: &[&str] = if missing {
            &["mktree", "-z", "--missing"]
        } else {
            &["mktree", "-z"]
        };
        self.git_input(args, &input)
    }

    fn update_ref(&self, name: &str, oid: &str) {
        self.git(&["update-ref", name, oid]);
    }

    /// The Bash reference CLI, run against this store from the subject repository.
    fn locks(&self, args: &[&str]) {
        Self::checked(self.locks_output(args), &format!("git locks {args:?}"));
    }

    /// The Bash reference CLI's complete result, success or not.
    fn locks_output(&self, args: &[&str]) -> Output {
        self.locks_input(args, b"")
    }

    /// The Bash reference CLI's complete result with `input` on stdin.
    fn locks_input(&self, args: &[&str], input: &[u8]) -> Output {
        use std::io::Write;
        let cli = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks");
        let mut child = Self::command("bash", &self.base().join("subject"))
            .arg(cli)
            .args(args)
            .env("GIT_LOCKS_STORE", &self.store)
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", "1000000")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run git-locks");
        let mut stdin = child.stdin.take().expect("stdin");
        let input = input.to_vec();
        // A command that does not read its input may close stdin first.
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let output = child.wait_with_output().expect("wait for git-locks");
        writer.join().expect("writer thread");
        output
    }

    /// Point the root at a tree holding one blob at `name`, building a subtree
    /// per component, and return the blob's object ID.
    fn single_entry(&self, name: &[u8], bytes: &[u8]) -> String {
        let oid = self.blob(bytes);
        let parts: Vec<&[u8]> = name.split(|byte| *byte == b'/').collect();
        let (leaf, parents) = parts.split_last().expect("a name has a leaf");
        let mut child = self.tree(&[("100644", "blob", &oid, leaf)], false);
        for parent in parents.iter().rev() {
            child = self.tree(&[("040000", "tree", &child, parent)], false);
        }
        self.update_ref(STATE_REF, &child);
        oid
    }

    fn read(&self) -> Result<Snapshot, ReadError> {
        Store::with_environment(&self.store, clean_environment()).read_state()
    }

    fn read_with(&self, environment: Vec<(OsString, OsString)>) -> Result<Snapshot, ReadError> {
        Store::with_environment(&self.store, environment).read_state()
    }

    /// The oracle: `git ls-tree -r -z` and `git cat-file blob` on the root.
    fn expected(&self) -> Snapshot {
        let root = self.git_text(&["rev-parse", "--verify", STATE_REF]);
        let listing = self.git(&["ls-tree", "-r", "-z", &root]);
        let mut entries = Vec::new();
        let mut blobs = BTreeMap::new();
        for row in listing
            .split(|byte| *byte == 0)
            .filter(|row| !row.is_empty())
        {
            let tab = row
                .iter()
                .position(|byte| *byte == b'\t')
                .expect("ls-tree row has a tab");
            let meta = String::from_utf8(row[..tab].to_vec()).expect("UTF-8 metadata");
            let fields: Vec<&str> = meta.split(' ').collect();
            let entry = Entry {
                mode: fields[0].to_owned(),
                kind: fields[1].to_owned(),
                oid: fields[2].to_owned(),
                name: row[tab + 1..].to_vec(),
            };
            blobs.insert(
                entry.oid.clone(),
                self.git(&["cat-file", "blob", &entry.oid]),
            );
            entries.push(entry);
        }
        Snapshot {
            root: Some(root),
            entries,
            blobs,
        }
    }
}

fn assert_store_read(
    result: Result<Snapshot, ReadError>,
    expected: fn(&ReadError) -> bool,
    label: &str,
) {
    match result {
        Ok(snapshot) => panic!("{label}: read was accepted: {snapshot:?}"),
        Err(error) => {
            assert!(expected(&error), "{label}: wrong error kind: {error:?}");
            assert_eq!(error.reason(), "store-read", "{label}");
        }
    }
}

fn authority(error: &ReadError) -> bool {
    matches!(error, ReadError::Authority(_))
}

fn unsupported(error: &ReadError) -> bool {
    matches!(error, ReadError::UnsupportedFormat(_))
}

fn corrupt(error: &ReadError) -> bool {
    matches!(error, ReadError::Corrupt(_))
}

fn operational(error: &ReadError) -> bool {
    matches!(error, ReadError::Operational(_))
}

/// Locks, a family and two semaphores, written by the Bash reference.
fn golden(format: &'static str) -> Fixture {
    let fixture = Fixture::new(format);
    fixture.locks(&[
        "claim", "--job", "solo", "--holder", "alice", "--note", "one lock", "solo.md",
    ]);
    fixture.locks(&["claim", "--job", "parent", "--holder", "bob", "src/"]);
    fixture.locks(&[
        "claim",
        "--job",
        "child",
        "--holder",
        "bob",
        "--parent",
        "parent",
        "docs/child.md",
    ]);
    fixture.locks(&["sem", "create", "gpu", "--capacity", "2"]);
    fixture.locks(&["sem", "create", "db", "--capacity", "1"]);
    fixture.locks(&[
        "sem", "acquire", "gpu", "--job", "trainer", "--holder", "carol",
    ]);
    fixture.locks(&[
        "sem", "acquire", "db", "--job", "migrator", "--holder", "dave",
    ]);
    fixture
}

#[test]
fn golden_store_matches_ls_tree_and_cat_file_in_both_formats() {
    for format in FORMATS {
        let fixture = golden(format);
        let snapshot = fixture
            .read()
            .unwrap_or_else(|error| panic!("{format}: {error}"));
        let expected = fixture.expected();
        assert!(
            expected.entries.len() >= 7,
            "{format}: the golden store is too small: {expected:?}"
        );
        assert_eq!(snapshot, expected, "{format}");
        assert_eq!(
            snapshot.root.as_ref().map(String::len),
            Some(fixture.oid_len()),
            "{format}"
        );
    }
}

/// The decoder accepts what the Bash reference writes, and every typed record
/// keeps the exact bytes `git cat-file blob` reports for its entry.
#[test]
fn golden_store_written_by_bash_decodes_in_both_formats() {
    for format in FORMATS {
        let fixture = golden(format);
        let snapshot = fixture
            .read()
            .unwrap_or_else(|error| panic!("{format}: {error}"));
        let state = decode(&snapshot).unwrap_or_else(|error| panic!("{format}: {error}"));
        assert_eq!(state.root, snapshot.root, "{format}");
        assert_eq!(state.entries.len(), snapshot.entries.len(), "{format}");
        let mut locks = BTreeMap::new();
        let mut slots = BTreeMap::new();
        let mut metas = BTreeMap::new();
        for (entry, decoded) in snapshot.entries.iter().zip(&state.entries) {
            assert_eq!(decoded.name, entry.name, "{format}");
            let raw = decoded.record.raw();
            assert_eq!(raw.oid(), entry.oid, "{format}");
            assert_eq!(
                raw.bytes(),
                fixture.git(&["cat-file", "blob", &entry.oid]),
                "{format}"
            );
            match &decoded.record {
                Record::Lock(lock) => {
                    locks.insert(lock.job().to_owned(), lock.clone());
                }
                Record::Slot(slot) => {
                    slots.insert(slot.job().to_owned(), slot.clone());
                }
                Record::SemaphoreMeta(meta) => {
                    metas.insert(meta.semaphore().to_owned(), meta.capacity());
                }
                Record::Opaque(_) => {}
            }
        }
        assert_eq!(
            locks.keys().map(String::as_str).collect::<Vec<_>>(),
            ["child", "parent", "solo"],
            "{format}"
        );
        assert_eq!(locks["child"].parent(), Some("parent"), "{format}");
        assert_eq!(locks["child"].paths(), ["docs/child.md"], "{format}");
        assert_eq!(locks["parent"].family(), 1, "{format}: the child bumped it");
        assert_eq!(locks["solo"].note(), Some("one lock"), "{format}");
        assert_eq!(locks["solo"].holder(), "alice", "{format}");
        assert_eq!(locks["solo"].claimed(), 1_000_000, "{format}");
        assert_eq!(
            metas,
            BTreeMap::from([("db".to_owned(), 1), ("gpu".to_owned(), 2)]),
            "{format}"
        );
        assert_eq!(slots["trainer"].semaphore(), "gpu", "{format}");
        assert_eq!(slots["migrator"].holder(), "dave", "{format}");
        assert_eq!(slots["migrator"].weight(), 1, "{format}");
    }
}

/// Each row of the rejection table, stored in a real store, is refused by the
/// Bash reference with the row's detail and by the decoder with the same one.
#[test]
fn bash_and_the_decoder_refuse_every_rejection_with_the_same_detail() {
    for format in FORMATS {
        for (entry, record, bash, _) in REJECTIONS {
            let fixture = Fixture::new(format);
            let oid = fixture.single_entry(entry.as_bytes(), record);
            let shown = record.escape_ascii();
            let detail = format!("refs/locks/{entry}: {}", bash.replace("OID", &oid));
            let output = fixture.locks_output(&["list"]);
            assert_eq!(
                (
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr).trim_end()
                ),
                (
                    Some(2),
                    format!(r#"{{"event":"error","reason":"store-read","detail":"{detail}"}}"#)
                        .as_str()
                ),
                "{format} {entry} {shown}: the Bash reference"
            );
            let snapshot = fixture
                .read()
                .unwrap_or_else(|error| panic!("{format} {entry}: {error}"));
            match decode(&snapshot) {
                Err(ReadError::Record(error)) => {
                    assert_eq!(error.to_string(), detail, "{format} {entry} {shown}");
                }
                other => panic!("{format} {entry} {shown}: {other:?}"),
            }
        }
    }
}

/// The store's blob object ID for `path`'s bytes: its `paths/` entry name, as
/// `path_ref` computes it with `git hash-object --stdin`.
fn path_hash(fixture: &Fixture) -> impl Fn(&str) -> String {
    |path: &str| fixture.git_input(&["hash-object", "--stdin"], path.as_bytes())
}

/// The codes of the Bash `doctor` findings on the fixture's store, sorted.
fn doctor_codes(fixture: &Fixture) -> Vec<String> {
    let output = fixture.locks_output(&["doctor"]);
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 doctor output");
    let mut codes: Vec<String> = stdout
        .lines()
        .filter_map(|line| line.split_once(r#""event":"finding","check":""#))
        .filter_map(|(_, rest)| rest.split_once('"'))
        .map(|(code, _)| code.to_owned())
        .collect();
    codes.sort_unstable();
    assert!(
        stdout
            .lines()
            .any(|line| line.contains(r#""event":"doctor""#)),
        "doctor ended without its verdict: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Exit 0 for a healthy store and 1 with findings; a signal or any other
    // status means the verdict cannot be trusted.
    assert_eq!(
        output.status.code(),
        Some(i32::from(!codes.is_empty())),
        "doctor's exit status disagrees with its findings: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    codes
}

/// The decoded `detail` of a Bash `store-read` error line: the whole of
/// `stderr` must be one `{"event":"error","reason":"store-read","detail":...}`
/// object, whose JSON string escapes are undone here. `None` for anything else.
fn store_read_detail(stderr: &str) -> Option<String> {
    let encoded = stderr
        .trim_end_matches('\n')
        .strip_prefix(r#"{"event":"error","reason":"store-read","detail":""#)?
        .strip_suffix(r#""}"#)?;
    let mut detail = String::new();
    let mut chars = encoded.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => {
                let unit = |chars: &mut std::str::Chars<'_>| -> Option<u32> {
                    let hex: String = chars.by_ref().take(4).collect();
                    (hex.len() == 4 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                        .then(|| u32::from_str_radix(&hex, 16).ok())?
                };
                match chars.next()? {
                    '"' => detail.push('"'),
                    '\\' => detail.push('\\'),
                    '/' => detail.push('/'),
                    'b' => detail.push('\u{8}'),
                    'f' => detail.push('\u{c}'),
                    'n' => detail.push('\n'),
                    'r' => detail.push('\r'),
                    't' => detail.push('\t'),
                    'u' => {
                        let high = unit(&mut chars)?;
                        let code = if (0xD800..0xDC00).contains(&high) {
                            if chars.next()? != '\\' || chars.next()? != 'u' {
                                return None;
                            }
                            let low = unit(&mut chars)?;
                            if !(0xDC00..0xE000).contains(&low) {
                                return None;
                            }
                            0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
                        } else {
                            high
                        };
                        detail.push(char::from_u32(code)?);
                    }
                    _ => return None,
                }
            }
            c if u32::from(c) < 0x20 => return None,
            c => detail.push(c),
        }
    }
    Some(detail)
}

#[test]
fn store_read_details_are_decoded_from_json() {
    let line =
        |detail: &str| format!(r#"{{"event":"error","reason":"store-read","detail":"{detail}"}}"#);
    assert_eq!(
        store_read_detail(&line(
            "job q: path 'a\\\"b\\\\c.md' \\u00e9 \\ud83d\\ude00 \\n\\t\\/\\b\\f\\r"
        ))
        .as_deref(),
        Some("job q: path 'a\"b\\c.md' \u{e9} \u{1f600} \n\t/\u{8}\u{c}\r")
    );
    assert_eq!(store_read_detail(&line("x")), Some("x".to_owned()));
    assert_eq!(
        store_read_detail(&format!("{}\n", line("x"))),
        Some("x".to_owned())
    );
    for bad in [
        line(r#"a"b"#),
        line(r"a\x"),
        line(r"\ud83d"),
        line(r"\ud83d\u0041"),
        line(r"\u+041"),
        r#"{"event":"error","reason":"usage","detail":"x"}"#.to_owned(),
        format!("{}\n{}", line("x"), line("y")),
    ] {
        assert_eq!(store_read_detail(&bad), None, "{bad}");
    }
}

/// Point the root at a tree of `(entry, blob)` rows, building subtrees.
fn tree_of(fixture: &Fixture, rows: &[(Vec<u8>, String)]) -> String {
    let mut leaves: Vec<(&str, &str, String, Vec<u8>)> = Vec::new();
    let mut directories: BTreeMap<Vec<u8>, Vec<(Vec<u8>, String)>> = BTreeMap::new();
    for (name, oid) in rows {
        match name.iter().position(|byte| *byte == b'/') {
            None => leaves.push(("100644", "blob", oid.clone(), name.clone())),
            Some(slash) => directories
                .entry(name[..slash].to_vec())
                .or_default()
                .push((name[slash + 1..].to_vec(), oid.clone())),
        }
    }
    for (directory, inner) in directories {
        leaves.push(("040000", "tree", tree_of(fixture, &inner), directory));
    }
    let rows: Vec<(&str, &str, &str, &[u8])> = leaves
        .iter()
        .map(|(mode, kind, oid, name)| (*mode, *kind, oid.as_str(), name.as_slice()))
        .collect();
    fixture.tree(&rows, false)
}

/// Each relationship fixture, stored in a real store in each format: the Bash
/// reference's `validate_relations` (through `list`) refuses it with the
/// table's detail or accepts it, its `doctor` reports the table's codes, and
/// the Rust mutation and diagnosis modes reach the same verdicts. Bash refuses
/// a root exactly when its `doctor` reports a finding other than
/// `parent-expired`.
#[test]
fn bash_and_both_rust_modes_agree_on_every_relationship_fixture() {
    for format in FORMATS {
        for relation in RELATIONS {
            let label = format!("{format} {}", relation.label);
            let fixture = Fixture::new(format);
            let hash = path_hash(&fixture);
            let rows: Vec<(Vec<u8>, String)> = relation
                .rows
                .iter()
                .map(|(name, record)| {
                    (
                        expand(name, &hash).into_bytes(),
                        fixture.blob(record.as_bytes()),
                    )
                })
                .collect();
            let root = tree_of(&fixture, &rows);
            fixture.update_ref(STATE_REF, &root);

            let output = fixture.locks_output(&["list"]);
            let bash = relation.bash.map(|detail| expand(detail, &hash));
            match &bash {
                None => assert_eq!(
                    output.status.code(),
                    Some(0),
                    "{label}: the Bash reference refused: {}",
                    String::from_utf8_lossy(&output.stderr)
                ),
                Some(detail) => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    assert_eq!(
                        (output.status.code(), store_read_detail(&stderr).as_deref()),
                        (Some(2), Some(detail.as_str())),
                        "{label}: the Bash reference: {stderr}"
                    );
                }
            }
            let doctor = doctor_codes(&fixture);
            assert_eq!(doctor, relation.codes, "{label}: the Bash doctor");
            assert_eq!(
                bash.is_some(),
                doctor.iter().any(|code| code != "parent-expired"),
                "{label}: the Bash writers and doctor disagree"
            );

            let state = decode(&fixture.read().expect("read")).expect("decode");
            assert_eq!(
                validate_relations(&state, 1_000_000, &hash).map_err(|error| match error {
                    ReadError::Relation(violation) => violation.to_string(),
                    other => panic!("{label}: not a relation error: {other:?}"),
                }),
                bash.map_or(Ok(()), Err),
                "{label}: the Rust mutation mode"
            );
            let mut codes: Vec<&str> = diagnose_relations(&state, 1_000_000, &hash)
                .iter()
                .map(Violation::code)
                .collect();
            codes.sort_unstable();
            assert_eq!(codes, relation.codes, "{label}: the Rust diagnosis mode");
        }
    }
}

/// Point the root at a tree holding `locks`.
fn store_locks(fixture: &Fixture, locks: &[Lock]) {
    let hash = path_hash(fixture);
    let rows: Vec<(Vec<u8>, String)> = rows(locks, &hash)
        .into_iter()
        .map(|(name, record)| (name.into_bytes(), fixture.blob(record.as_bytes())))
        .collect();
    if !rows.is_empty() {
        let root = tree_of(fixture, &rows);
        fixture.update_ref(STATE_REF, &root);
    }
}

/// The Bash reference run on the claims of one command: `claim` for one,
/// `batch` for several.
fn bash_claims(fixture: &Fixture, claims: &[Claim]) -> Output {
    let ttl = TTL.to_string();
    if let [claim] = claims {
        let mut args = vec![
            "claim",
            "--job",
            claim.job,
            "--holder",
            claim.holder,
            "--ttl",
            &ttl,
        ];
        if let Some(parent) = claim.parent {
            args.extend(["--parent", parent]);
        }
        args.push("--");
        args.extend(claim.paths);
        return fixture.locks_output(&args);
    }
    let mut input = String::new();
    for claim in claims {
        let parent = claim
            .parent
            .map_or_else(String::new, |parent| format!("parent: {parent}\n"));
        write!(
            input,
            "job: {}\nholder: {}\nttl: {ttl}\n{parent}paths:\n{}\n\n",
            claim.job,
            claim.holder,
            claim.paths.join("\n")
        )
        .expect("write to a String");
    }
    fixture.locks_input(&["batch"], input.as_bytes())
}

/// Each claim refusal fixture, stored in a real store in each format: the
/// Bash reference refuses it with exactly the table's lines, in order, and
/// exit status 1. `tests/claim.rs` checks the Rust decisions against the same
/// lines.
#[test]
fn bash_refuses_every_claim_fixture_with_the_table_lines() {
    for format in FORMATS {
        for case in CASES {
            let label = format!("{format} {}", case.label);
            let fixture = Fixture::new(format);
            store_locks(&fixture, case.locks);
            let output = bash_claims(&fixture, case.claims);
            let expected: String = case.refusals.iter().flat_map(|lines| lines.iter()).fold(
                String::new(),
                |mut text, line| {
                    text.push_str(line);
                    text.push('\n');
                    text
                },
            );
            assert_eq!(
                (
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout).into_owned(),
                    String::from_utf8_lossy(&output.stderr).into_owned()
                ),
                (Some(1), String::new(), expected),
                "{label}"
            );
        }
    }
}

/// A prefix claim beside a stored lock: the Bash reference changes exactly the
/// entries the Rust plan changes, with the directory generation entries of
/// every prefix above the claim and of the claim itself among them, each
/// pointing at the new record. Record object IDs differ because Bash draws a
/// random acquisition identifier.
#[test]
fn bash_and_the_planner_change_the_same_entries_for_a_prefix_claim() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        store_locks(
            &fixture,
            &[Lock {
                job: "d",
                holder: "h",
                expires: 2_000_000,
                parent: None,
                note: None,
                paths: &["docs/a.md", "src"],
            }],
        );
        fixture.locks(&["claim", "--job", "old", "--holder", "h", "src/x/y.md"]);
        fixture.locks(&["release", "--job", "old"]);
        let before = decode(&fixture.read().expect("read")).expect("decode");
        let request = ClaimRequest {
            job: "j".into(),
            holder: "h".into(),
            expires: NOW + TTL,
            parent: None,
            note: None,
            acquisition: "q".into(),
            paths: vec!["src/x/".into()],
        };
        let hash = path_hash(&fixture);
        let planned = plan_claim(&before, &request, NOW, |bytes| {
            fixture.git_input(&["hash-object", "--stdin"], bytes)
        })
        .expect("plan");
        let Some(Decision::Granted(grant)) = planned.decisions.first() else {
            panic!("{format}: not granted: {:?}", planned.decisions);
        };
        let planned_changes: BTreeMap<String, Option<bool>> = planned
            .plan
            .transitions()
            .filter_map(|(entry, transition)| {
                let entry = String::from_utf8(entry.to_vec()).expect("UTF-8 entry");
                match &transition.after {
                    After::Verify => None,
                    After::Delete => Some((entry, None)),
                    After::Write(oid) => Some((entry, Some(*oid == grant.record))),
                }
            })
            .collect();

        fixture.locks(&[
            "claim", "--job", "j", "--holder", "h", "--ttl", "1000", "src/x/",
        ]);
        let after = decode(&fixture.read().expect("read")).expect("decode");
        let oids = |state: &git_locks_core::State| -> BTreeMap<String, String> {
            state
                .entries
                .iter()
                .map(|entry| {
                    (
                        String::from_utf8(entry.name.clone()).expect("UTF-8 entry"),
                        entry.record.raw().oid().to_owned(),
                    )
                })
                .collect()
        };
        let (old, new) = (oids(&before), oids(&after));
        let record = &new["jobs/j"];
        let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        let bash_changes: BTreeMap<String, Option<bool>> = names
            .into_iter()
            .filter(|name| old.get(*name) != new.get(*name))
            .map(|name| ((*name).clone(), new.get(name).map(|oid| oid == record)))
            .collect();
        assert_eq!(planned_changes, bash_changes, "{format}");
        for (entry, transition) in planned.plan.transitions() {
            let entry = String::from_utf8(entry.to_vec()).expect("UTF-8 entry");
            assert_eq!(
                transition.before.as_ref(),
                old.get(&entry),
                "{format}: the expectation for {entry}"
            );
        }
        for prefix in ["src/", "src/x/"] {
            // The released claim on src/x/y.md left both tokens behind, so the
            // plan moves each from the value it read.
            let entry = format!("dirs/{}", hash(prefix));
            assert!(old.contains_key(&entry), "{format}: {prefix} has a token");
            assert_eq!(
                planned_changes.get(&entry),
                Some(&Some(true)),
                "{format} {entry}"
            );
        }
    }
}

/// Point the root at a tree holding `sems`, and return the object ID of each
/// stored entry by name.
fn store_sems(fixture: &Fixture, sems: &[Sem]) -> BTreeMap<String, String> {
    let rows: Vec<(String, String)> = sem_rows(sems)
        .into_iter()
        .map(|(name, record)| (name, fixture.blob(record.as_bytes())))
        .collect();
    if !rows.is_empty() {
        let tree: Vec<(Vec<u8>, String)> = rows
            .iter()
            .map(|(name, oid)| (name.clone().into_bytes(), oid.clone()))
            .collect();
        fixture.update_ref(STATE_REF, &tree_of(fixture, &tree));
    }
    rows.into_iter().collect()
}

/// The Bash reference run on one semaphore table command: its exit status,
/// stdout and stderr. A `with` admission reports only its `acquired` lines,
/// as its stdout.
fn bash_sem(
    fixture: &Fixture,
    stored: &BTreeMap<String, String>,
    command: &SemCommand,
) -> (Option<i32>, String, String) {
    let ttl = SEM_TTL.to_string();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 output");
    let output = match command {
        SemCommand::Create { name, capacity } => {
            let capacity = capacity.to_string();
            fixture.locks_output(&["sem", "create", name, "--capacity", &capacity])
        }
        SemCommand::Acquire {
            job,
            sems: [(name, None)],
        } => fixture.locks_output(&[
            "sem", "acquire", name, "--job", job, "--holder", "h", "--ttl", &ttl,
        ]),
        SemCommand::Acquire { job, sems } => {
            let claims: Vec<String> = sems
                .iter()
                .map(|(name, count)| {
                    count.map_or_else(|| (*name).to_owned(), |count| format!("{name}*{count}"))
                })
                .collect();
            let mut args = vec!["with", "--job", job, "--holder", "h", "--ttl", &ttl];
            for claim in &claims {
                args.extend(["--sem", claim.as_str()]);
            }
            args.extend(["--", "true"]);
            let output = fixture.locks_output(&args);
            if output.status.success() {
                let acquired = text(output.stderr)
                    .lines()
                    .filter(|line| line.contains(r#""event":"acquired""#))
                    .fold(String::new(), |mut acquired, line| {
                        acquired.push_str(line);
                        acquired.push('\n');
                        acquired
                    });
                return (Some(0), acquired, String::new());
            }
            output
        }
        SemCommand::Release {
            name,
            job,
            record,
            acquisition,
        } => {
            let stale = "0".repeat(fixture.oid_len());
            let current = stored
                .get(&format!("sem/{name}/slots/{job}"))
                .cloned()
                .unwrap_or_default();
            let mut args = vec!["sem", "release", name, "--job", job];
            match record {
                RecordGuard::Absent => {}
                RecordGuard::Current => args.extend(["--record", current.as_str()]),
                RecordGuard::Stale => args.extend(["--record", stale.as_str()]),
            }
            if let Some(acquisition) = acquisition {
                args.extend(["--acquisition", acquisition]);
            }
            fixture.locks_output(&args)
        }
        SemCommand::Show { name } => fixture.locks_output(&["sem", "show", name]),
        SemCommand::Delete { name } => fixture.locks_output(&["sem", "delete", name]),
    };
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// Each semaphore fixture, stored in a real store in each format: the Bash
/// reference prints exactly the table's lines, on stdout for an outcome and on
/// stderr for a refusal, with the table's exit status and nothing on the
/// other stream. `tests/semaphore.rs` checks the Rust decisions against the
/// same lines.
#[test]
fn bash_prints_every_semaphore_fixture_line() {
    for format in FORMATS {
        for case in SEM_CASES {
            let label = format!("{format} {}", case.label);
            let fixture = Fixture::new(format);
            let stored = store_sems(&fixture, case.sems);
            let (exit, stdout, stderr) = bash_sem(&fixture, &stored, &case.command);
            let (printed, silent) = if case.exit == 0 {
                (stdout, stderr)
            } else {
                (stderr, stdout)
            };
            let lines: Vec<String> = printed
                .lines()
                .zip(case.lines.iter().copied().chain(std::iter::repeat("")))
                .map(|(line, expected)| masked(line, expected))
                .collect();
            assert_eq!(
                (exit, lines, silent),
                (
                    Some(case.exit),
                    case.lines.iter().map(|line| (*line).to_owned()).collect(),
                    String::new()
                ),
                "{label}"
            );
        }
    }
}

/// The Bash reference run on one renewal, release or sweep table command: its
/// exit status, stdout and stderr. `store_locks` must have stored the case.
fn bash_lifecycle(fixture: &Fixture, command: &LifecycleCommand) -> (Option<i32>, String, String) {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 output");
    let current = |job: &str| -> String {
        let state = decode(&fixture.read().expect("read")).expect("decode");
        state
            .entries
            .iter()
            .find(|entry| entry.name == format!("jobs/{job}").as_bytes())
            .map(|entry| entry.record.raw().oid().to_owned())
            .unwrap_or_default()
    };
    let acquisition = |job: &str, guard: AcquisitionGuard| match guard {
        AcquisitionGuard::Absent => None,
        AcquisitionGuard::Value(value) => Some(value.to_owned()),
        AcquisitionGuard::Record => Some(current(job)),
    };
    let mut args: Vec<String> = Vec::new();
    match command {
        LifecycleCommand::Extend {
            job,
            ttl,
            acquisition: guard,
        } => {
            args.extend(["extend", "--job", job, "--ttl"].map(str::to_owned));
            args.push(ttl.to_string());
            if let Some(value) = acquisition(job, *guard) {
                args.extend(["--acquisition".to_owned(), value]);
            }
        }
        LifecycleCommand::Release(released) => {
            args.push("release".to_owned());
            for one in *released {
                args.extend(["--job".to_owned(), one.job.to_owned()]);
                let record = match one.record {
                    LifecycleRecordGuard::Absent => None,
                    LifecycleRecordGuard::Current => Some(current(one.job)),
                    LifecycleRecordGuard::Stale => Some("0".repeat(fixture.oid_len())),
                };
                let mut guards: Vec<[String; 2]> = Vec::new();
                if let Some(record) = record {
                    guards.push(["--record".to_owned(), record]);
                }
                if let Some(value) = acquisition(one.job, one.acquisition) {
                    guards.push(["--acquisition".to_owned(), value]);
                }
                if one.reversed {
                    guards.reverse();
                }
                args.extend(guards.into_iter().flatten());
            }
        }
        LifecycleCommand::Sweep => args.push("sweep".to_owned()),
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = fixture.locks_output(&args);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// Each renewal, release and sweep fixture, stored in a real store in each
/// format: the Bash reference prints exactly the table's lines, on stdout for
/// an outcome and on stderr for a refusal, with the table's exit status and
/// nothing on the other stream. `tests/lifecycle.rs` checks the Rust
/// decisions against the same lines.
#[test]
fn bash_prints_every_lifecycle_fixture_line() {
    for format in FORMATS {
        for case in LIFECYCLE_CASES {
            let label = format!("{format} {}", case.label);
            let fixture = Fixture::new(format);
            store_locks(&fixture, case.locks);
            let (exit, stdout, stderr) = bash_lifecycle(&fixture, &case.command);
            let (printed, silent) = if case.exit == 0 {
                (stdout, stderr)
            } else {
                (stderr, stdout)
            };
            assert_eq!(
                (exit, printed.lines().collect::<Vec<_>>(), silent),
                (Some(case.exit), case.lines.to_vec(), String::new()),
                "{label}"
            );
        }
    }
}

#[test]
fn a_planned_renewal_names_the_record_that_bash_writes() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        store_locks(
            &fixture,
            &[Lock {
                job: "j",
                holder: "h",
                expires: NOW + 60,
                parent: None,
                note: Some("keep this note"),
                paths: &["x.md", "src/"],
            }],
        );
        let state = decode(&fixture.read().expect("read")).expect("decode");
        let request = ExtendRequest {
            job: "j".into(),
            ttl: 120,
            acquisition: Some("a-j".into()),
        };
        let planned = plan_extend(&state, &request, NOW, |bytes| {
            fixture.git_input(&["hash-object", "--stdin"], bytes)
        })
        .expect("plan renewal");
        let ExtendDecision::Extended { record, .. } = planned.decision else {
            panic!("{format}: expected a renewal: {:?}", planned.decision);
        };

        fixture.locks(&[
            "extend",
            "--job",
            "j",
            "--ttl",
            "120",
            "--acquisition",
            "a-j",
        ]);
        assert_eq!(
            fixture.git_text(&["rev-parse", "refs/locks/state:jobs/j"]),
            record,
            "{format}: Bash must publish the planner's record OID"
        );
    }
}

/// The healthy store the Bash reference writes, with a family and two
/// semaphores, passes both modes.
#[test]
fn golden_store_written_by_bash_passes_both_relationship_modes() {
    for format in FORMATS {
        let fixture = golden(format);
        let state = decode(&fixture.read().expect("read")).expect("decode");
        let hash = path_hash(&fixture);
        assert_eq!(
            validate_relations(&state, 1_000_000, &hash),
            Ok(()),
            "{format}"
        );
        assert_eq!(diagnose_relations(&state, 1_000_000, &hash), [], "{format}");
        assert!(doctor_codes(&fixture).is_empty(), "{format}");
    }
}

/// `expires: 0042` decodes to 42 from a real store in each format, and the
/// decoder keeps the stored bytes that Git hashes to the entry's object ID.
/// (`test/output-contract.py` pins the Bash reference's reading of the same rule.)
#[test]
fn leading_zero_numbers_read_as_decimal_in_a_real_store() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let text = b"schema: git-locks/1\njob: zeros\nholder: alice\nclaimed: 0000\nexpires: 0042\nfamily: 007\nacquisition: a-1\npaths:\nzeros.md";
        let oid = fixture.single_entry(b"jobs/zeros", text);
        let state = decode(&fixture.read().expect("read")).expect("decode");
        let Record::Lock(lock) = &state.entries[0].record else {
            panic!("{format}: not a lock");
        };
        assert_eq!((lock.claimed(), lock.expires(), lock.family()), (0, 42, 7));
        assert_eq!(lock.raw().bytes(), text, "{format}");
        assert_eq!(lock.raw().oid(), oid, "{format}");
        assert_eq!(
            fixture.git_input(&["hash-object", "--stdin"], lock.raw().bytes()),
            oid,
            "{format}: Git hashes the kept bytes to the entry's object ID"
        );
    }
}

#[test]
fn store_without_root_is_an_empty_snapshot() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        assert_eq!(fixture.read(), Ok(Snapshot::default()), "{format}");
    }
}

#[test]
fn packed_direct_root_is_read() {
    for format in FORMATS {
        let fixture = golden(format);
        fixture.git(&["pack-refs", "--all", "--prune"]);
        assert!(
            !fixture.store.join(STATE_REF).exists(),
            "{format}: the root is still loose"
        );
        assert_eq!(fixture.read(), Ok(fixture.expected()), "{format}");
    }
}

#[test]
fn case_distinct_nested_entry_names_and_unicode_bytes_are_read() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let upper = fixture.blob(b"upper\n");
        let lower = fixture.blob(b"lower\n");
        let unicode = fixture.blob("note: ünïcødé ✓\n".as_bytes());
        let empty = fixture.blob(b"");
        let nested = fixture.tree(&[("100644", "blob", &empty, b"x.md-y")], false);
        let root = fixture.tree(
            &[
                ("100644", "blob", &upper, b"Lock"),
                ("100644", "blob", &lower, b"lock"),
                ("100644", "blob", &unicode, b"u"),
                ("040000", "tree", &nested, b"dir_9"),
            ],
            false,
        );
        fixture.update_ref(STATE_REF, &root);
        let snapshot = fixture
            .read()
            .unwrap_or_else(|error| panic!("{format}: {error}"));
        assert_eq!(snapshot, fixture.expected(), "{format}");
        let names: Vec<&[u8]> = snapshot
            .entries
            .iter()
            .map(|entry| entry.name.as_slice())
            .collect();
        assert!(
            names.contains(&b"dir_9/x.md-y".as_slice()),
            "{format}: {names:?}"
        );
        assert_eq!(snapshot.blobs[&empty], b"", "{format}");
        assert_eq!(
            snapshot.blobs[&unicode],
            "note: ünïcødé ✓\n".as_bytes(),
            "{format}"
        );
    }
}

/// Every entry the Bash `snapshot` refuses during its read
/// (`lib/050-the-snapshot.sh`) is refused here too, including names with
/// leading or trailing spaces.
#[test]
fn entries_outside_the_entry_rule_are_refused() {
    for format in FORMATS {
        let cases: [(&str, &str, &str, &[u8]); 12] = [
            ("executable mode", "100755", "record", b"x"),
            ("symlink mode", "120000", "record", b"x"),
            ("unicode name", "100644", "record", "ünïcødé".as_bytes()),
            ("space in name", "100644", "record", b"a b"),
            // Bash once stripped these spaces before its name check and accepted
            // the entry under another name (git-stunts/locks#202).
            ("leading space", "100644", "record", b" x"),
            ("trailing space", "100644", "record", b"x "),
            (
                "trailing space in nested name",
                "100644",
                "record",
                b"jobs/j1 ",
            ),
            ("leading dot", "100644", "record", b".x"),
            ("leading dash", "100644", "record", b"-x"),
            ("NUL in record", "100644", "nul", b"x"),
            ("dot component", "100644", "record", b"a/./b"),
            ("dot-dot component", "100644", "record", b"a/../b"),
        ];
        for (label, mode, which, name) in cases {
            let fixture = Fixture::new(format);
            let bytes: &[u8] = if which == "nul" {
                b"job: j\0\n"
            } else {
                b"job: j\n"
            };
            let oid = fixture.blob(bytes);
            // Nested names need a subtree per component; build them bottom up.
            let parts: Vec<&[u8]> = name.split(|byte| *byte == b'/').collect();
            let (leaf, parents) = parts.split_last().expect("a name has a leaf");
            let mut child = fixture.tree(&[(mode, "blob", &oid, leaf)], false);
            for parent in parents.iter().rev() {
                child = fixture.tree(&[("040000", "tree", &child, parent)], false);
            }
            fixture.update_ref(STATE_REF, &child);
            assert_store_read(fixture.read(), unsupported, &format!("{format} {label}"));
        }
        let fixture = Fixture::new(format);
        let oid = fixture.blob(b"job: j\n");
        let duplicate = fixture.tree(
            &[
                ("100644", "blob", &oid, b"x"),
                ("100644", "blob", &oid, b"x"),
            ],
            false,
        );
        fixture.update_ref(STATE_REF, &duplicate);
        assert_store_read(
            fixture.read(),
            corrupt,
            &format!("{format} duplicate entry"),
        );
    }
}

#[test]
fn malformed_packed_refs_is_an_authority_error() {
    for format in FORMATS {
        let fixture = golden(format);
        fixture.git(&["pack-refs", "--all", "--prune"]);
        let packed = fixture.store.join("packed-refs");
        let mut contents = fs::read(&packed).expect("read packed-refs");
        contents.extend_from_slice(b"not a packed ref\n");
        fs::write(&packed, contents).expect("damage packed-refs");
        assert_store_read(fixture.read(), authority, &format!("{format} packed-refs"));
    }
}

/// A path Git does not recognize as a repository is an operational failure,
/// not damaged state authority in a store.
#[test]
fn path_that_is_not_a_repository_is_operational() {
    let scratch = Scratch::new();
    let empty = scratch.0.join("empty");
    fs::create_dir(&empty).expect("empty directory");
    let file = scratch.0.join("file");
    fs::write(&file, b"not a repository\n").expect("plain file");
    for (label, path) in [
        ("missing path", scratch.0.join("missing.git")),
        ("empty directory", empty),
        ("plain file", file),
    ] {
        assert_store_read(
            Store::with_environment(&path, clean_environment()).read_state(),
            operational,
            label,
        );
    }
}

#[test]
fn recovery_opens_the_selected_subject_by_its_physical_git_directory() {
    let fixture = Fixture::new("sha1");
    let subject = fixture.base().join("subject");
    let mut environment = clean_environment();
    environment.push(("GIT_LOCKS_STORE".into(), "self".into()));
    let selected = select_store(&environment, &subject).expect("select the subject");
    assert!(selected.is_self());
    let physical = fs::canonicalize(subject.join(".git")).expect("resolve the subject");
    let store = selected
        .into_recovery_store(&physical)
        .expect("open the subject for recovery");
    assert!(
        store
            .read_state()
            .expect("read the empty subject")
            .root
            .is_none()
    );
}

#[test]
fn store_disappearing_after_selection_is_a_state_authority_error() {
    for format in FORMATS {
        let fixture = golden(format);
        let mut environment = clean_environment();
        environment.push((
            "GIT_LOCKS_STORE".into(),
            fixture.store.clone().into_os_string(),
        ));
        let selected =
            select_store(&environment, &fixture.base().join("subject")).expect("select live store");
        assert_eq!(selected.path(), fixture.store);
        let store = selected.into_store();
        let before = store.read_state().expect("read selected store");
        assert!(before.root.is_some(), "{format}: fixture has no state root");

        let moved = fixture.base().join("moved.git");
        fs::rename(&fixture.store, &moved).expect("move the store after selection");
        let error = store.read_state().expect_err("the selected store is gone");
        assert!(authority(&error), "{format}: {error}");
        assert_eq!(error.reason(), "store-read", "{format}: {error}");
        assert!(
            error
                .to_string()
                .starts_with("state authority: cannot enumerate state refs:"),
            "{format}: {error}"
        );
        assert!(
            !fixture.store.exists(),
            "{format}: read recreated the store"
        );

        fs::rename(&moved, &fixture.store).expect("restore the selected store");
        assert_eq!(store.read_state().expect("read restored store"), before);
    }
}

/// A corrupt object makes `cat-file --batch` exit while its input is still
/// being written; Git's failure, not the broken pipe, decides the error.
#[test]
fn corrupt_object_in_a_large_batch_is_corrupt() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let sources = fixture.base().join("sources");
        fs::create_dir(&sources).expect("sources");
        let mut paths = String::new();
        for n in 0..4000 {
            let path = sources.join(format!("{n}"));
            fs::write(&path, format!("job: j{n}\n")).expect("write source");
            writeln!(paths, "{}", path.display()).expect("write to a String");
        }
        let oids = fixture.git_input(&["hash-object", "-w", "--stdin-paths"], paths.as_bytes());
        let mut oids: Vec<&str> = oids.lines().collect();
        oids.sort_unstable();
        let names: Vec<String> = (0..oids.len()).map(|n| format!("e{n}")).collect();
        let rows: Vec<(&str, &str, &str, &[u8])> = oids
            .iter()
            .zip(&names)
            .map(|(oid, name)| ("100644", "blob", *oid, name.as_bytes()))
            .collect();
        let root = fixture.tree(&rows, false);
        fixture.update_ref(STATE_REF, &root);
        // Damage the first object cat-file reads: requests are sorted.
        let first = oids[0];
        let loose = fixture
            .store
            .join("objects")
            .join(&first[..2])
            .join(&first[2..]);
        fs::set_permissions(&loose, fs::Permissions::from_mode(0o644)).expect("chmod object");
        fs::write(&loose, b"not a zlib stream").expect("damage object");
        assert_store_read(fixture.read(), corrupt, &format!("{format} corrupt object"));
    }
}

#[test]
fn symbolic_dangling_and_cyclic_roots_are_refused() {
    for format in FORMATS {
        for mode in ["dangling", "chain", "cycle", "resolved"] {
            let fixture = Fixture::new(format);
            let target = "refs/private/target";
            match mode {
                "resolved" => {
                    let empty = fixture.tree(&[], false);
                    fixture.update_ref(target, &empty);
                }
                "chain" => {
                    fixture.git(&["symbolic-ref", target, "refs/private/missing"]);
                }
                "cycle" => {
                    fixture.git(&["symbolic-ref", target, STATE_REF]);
                }
                _ => {}
            }
            fixture.git(&["symbolic-ref", STATE_REF, target]);
            assert_store_read(fixture.read(), authority, &format!("{format} {mode}"));
        }
    }
}

#[test]
fn broken_root_files_are_refused() {
    for format in FORMATS {
        for (mode, contents) in [
            ("empty", String::new()),
            ("malformed", "not a ref\n".to_owned()),
        ] {
            let fixture = Fixture::new(format);
            fs::create_dir_all(fixture.store.join("refs/locks")).expect("refs/locks");
            fs::write(fixture.store.join(STATE_REF), contents).expect("write root");
            assert_store_read(fixture.read(), authority, &format!("{format} {mode}"));
        }
    }
}

#[test]
fn missing_root_object_is_refused() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        fs::create_dir_all(fixture.store.join("refs/locks")).expect("refs/locks");
        fs::write(
            fixture.store.join(STATE_REF),
            format!("{}\n", "f".repeat(fixture.oid_len())),
        )
        .expect("write root");
        assert_store_read(
            fixture.read(),
            corrupt,
            &format!("{format} missing root object"),
        );
    }
}

#[test]
fn missing_entry_object_is_refused() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let absent = "e".repeat(fixture.oid_len());
        let root = fixture.tree(&[("100644", "blob", &absent, b"gone")], true);
        fixture.update_ref(STATE_REF, &root);
        assert_store_read(
            fixture.read(),
            corrupt,
            &format!("{format} missing entry object"),
        );
    }
}

#[test]
fn non_tree_root_is_refused() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let blob = fixture.blob(b"not a tree\n");
        fixture.update_ref(STATE_REF, &blob);
        assert_store_read(fixture.read(), unsupported, &format!("{format} blob root"));
    }
}

#[test]
fn legacy_refs_alone_or_beside_a_root_are_refused() {
    for format in FORMATS {
        let fixture = Fixture::new(format);
        let record = fixture.blob(b"job: legacy\n");
        fixture.update_ref("refs/locks/legacy.md", &record);
        assert_store_read(fixture.read(), authority, &format!("{format} legacy only"));
        let root = fixture.tree(&[("100644", "blob", &record, b"x")], false);
        fixture.update_ref(STATE_REF, &root);
        assert_store_read(
            fixture.read(),
            authority,
            &format!("{format} legacy beside root"),
        );
    }
}

#[test]
fn hostile_inherited_environment_does_not_change_the_read() {
    for format in FORMATS {
        let fixture = golden(format);
        let expected = fixture.expected();
        let base = fixture.base();
        let foreign = Fixture::new(if format == "sha1" { "sha256" } else { "sha1" });
        let malformed = base.join("malformed.config");
        fs::write(&malformed, "[core\n\tthis is not configuration\n").expect("write config");
        let home = base.join("home");
        fs::create_dir_all(home.join(".config/git")).expect("home");
        fs::copy(&malformed, home.join(".gitconfig")).expect("home config");
        fs::copy(&malformed, home.join(".config/git/config")).expect("xdg config");
        let foreign_git = foreign.store.display().to_string();
        let subject_git = base.join("subject/.git").display().to_string();
        let mut environment = clean_environment();
        for (name, value) in [
            ("GIT_DIR", subject_git.as_str()),
            ("GIT_COMMON_DIR", foreign_git.as_str()),
            ("GIT_OBJECT_DIRECTORY", &format!("{foreign_git}/objects")),
            (
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                &format!("{foreign_git}/objects"),
            ),
            ("GIT_WORK_TREE", &base.join("subject").display().to_string()),
            ("GIT_INDEX_FILE", &format!("{subject_git}/index")),
            ("GIT_NAMESPACE", "foreign"),
            (
                "GIT_DEFAULT_HASH",
                if format == "sha1" { "sha256" } else { "sha1" },
            ),
            ("GIT_CONFIG_GLOBAL", &malformed.display().to_string()),
            ("GIT_CONFIG_SYSTEM", &malformed.display().to_string()),
            ("GIT_CONFIG_NOSYSTEM", "0"),
            (
                "GIT_CONFIG_PARAMETERS",
                "'core.bare=false' 'this is not configuration",
            ),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.hooksPath"),
            ("GIT_CONFIG_VALUE_0", "/nonexistent"),
            ("GIT_REPLACE_REF_BASE", "refs/locks/"),
            ("HOME", &home.display().to_string()),
            (
                "XDG_CONFIG_HOME",
                &home.join(".config").display().to_string(),
            ),
            ("LC_ALL", "C.UTF-8"),
        ] {
            environment.retain(|(existing, _)| existing != name);
            environment.push((name.into(), value.into()));
        }
        assert_eq!(fixture.read_with(environment), Ok(expected), "{format}");
    }
}

#[test]
fn replace_refs_do_not_change_the_read() {
    for format in FORMATS {
        let fixture = golden(format);
        let expected = fixture.expected();
        let root = expected.root.clone().expect("golden root");
        let substitute_tree = fixture.tree(&[], false);
        fixture.git(&["replace", &root, &substitute_tree]);
        let record = &expected.entries[0].oid;
        let substitute_blob = fixture.blob(b"holder: impostor\n");
        fixture.git(&["replace", record, &substitute_blob]);
        // Positive control: ordinary Git really sees both substitutions.
        assert_eq!(
            fixture.git(&["cat-file", "blob", record]),
            b"holder: impostor\n",
            "{format}"
        );
        assert!(
            fixture.git(&["ls-tree", "-r", &root]).is_empty(),
            "{format}"
        );
        assert_eq!(fixture.read(), Ok(expected), "{format}");
    }
}

#[test]
fn store_hooks_and_fsmonitor_stay_inert() {
    for format in FORMATS {
        let fixture = golden(format);
        let expected = fixture.expected();
        let log = fixture.base().join("hook.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$0\" >> '{}'\nexit 0\n",
            log.display()
        );
        let custom = fixture.base().join("custom hooks");
        fs::create_dir_all(&custom).expect("custom hooks");
        for directory in [fixture.store.join("hooks"), custom.clone()] {
            for name in ["reference-transaction", "post-index-change", "pre-auto-gc"] {
                let hook = directory.join(name);
                fs::write(&hook, &script).expect("write hook");
                fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod hook");
            }
        }
        let monitor = fixture.base().join("monitor");
        fs::write(&monitor, &script).expect("write monitor");
        fs::set_permissions(&monitor, fs::Permissions::from_mode(0o755)).expect("chmod monitor");
        // Positive control: plain Git really runs the store's default hook.
        let control = fixture.blob(b"calibration\n");
        fixture.update_ref("refs/private/calibration", &control);
        assert!(log.exists(), "{format}: the hook control did not run");
        fs::remove_file(&log).expect("reset hook log");
        fixture.git(&["update-ref", "-d", "refs/private/calibration"]);
        fs::remove_file(&log).expect("reset hook log");
        fixture.git(&["config", "core.hooksPath", &custom.display().to_string()]);
        fixture.git(&["config", "core.fsmonitor", &monitor.display().to_string()]);
        assert_eq!(fixture.read(), Ok(expected), "{format}");
        assert!(
            !log.exists(),
            "{format}: a hook ran: {:?}",
            fs::read_to_string(&log)
        );
    }
}

/// A clock that never moves and counts how often it is read: a read under a
/// budget consults it, so the count rises, but the budget never runs out; an
/// unbounded read never consults it.
#[derive(Default)]
struct CountingClock {
    base: OnceLock<Instant>,
    reads: AtomicUsize,
}

impl Clock for CountingClock {
    fn now(&self) -> Instant {
        self.reads.fetch_add(1, Ordering::Relaxed);
        *self.base.get_or_init(Instant::now)
    }

    fn sleep(&self, _: Duration) {
        std::thread::yield_now();
    }
}

/// `read_legacy_state` keeps the store's read budget, as `read_state` does,
/// for a legacy store and for one that already has a root.
#[test]
fn legacy_reads_keep_the_store_read_budget() {
    for format in FORMATS {
        for migrated in [false, true] {
            let fixture = Fixture::new(format);
            if migrated {
                fixture.single_entry(b"jobs/a", b"legacy\n");
            } else {
                let oid = fixture.blob(b"legacy\n");
                fixture.update_ref("refs/locks/jobs/a", &oid);
            }
            let clock = Arc::new(CountingClock::default());
            let store = Store::with_environment(&fixture.store, clean_environment())
                .with_read_budget(GIT_BUDGET, clock.clone());
            let snapshot = store.read_legacy_state().expect("a legacy read");
            assert_eq!(snapshot.entries.len(), 1, "{format} migrated={migrated}");
            assert!(
                clock.reads.load(Ordering::Relaxed) > 0,
                "{format} migrated={migrated}: the read ignored its budget"
            );
        }
    }
}
