//! `git-locks-preview extend`, `release` and `sweep` beside the Bash
//! reference (git-stunts/locks#147). Each case builds the same store twice
//! through `bin/git-locks`, runs the step with the reference on one and the
//! preview on the other, and requires the same exit status and lines, with
//! record and acquisition IDs masked, the same root entries, the same
//! reference `list`, and a clean reference `doctor`. Reservations renewed and
//! released across implementations under `--acquisition`, the independent
//! release guards, single root updates for family cascades, a malformed
//! record and concurrent renewals and releases from both implementations
//! complete it. Every clock is `GIT_LOCKS_NOW`; no test sleeps or measures
//! time.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");

/// The lease clock of every step unless a case sets another.
const NOW: u64 = 1_000_000;

/// Which executable runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    Preview,
    Reference,
}

impl Program {
    const fn other(self) -> Self {
        match self {
            Self::Preview => Self::Reference,
            Self::Reference => Self::Preview,
        }
    }
}

/// A subject repository and its store under a private directory, removed
/// when dropped.
struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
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

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-lifecycle-{}-{}",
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

    /// The command [`Self::run`] runs, with its output piped.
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
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// `program ARGS` must succeed; its stdout.
    fn ok(&self, program: Program, args: &[&str], now: u64) -> String {
        let output = self.run(program, args, now);
        assert!(output.status.success(), "{program:?} {args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    }

    /// The reference must succeed.
    fn reference(&self, args: &[&str], now: u64) -> String {
        self.ok(Program::Reference, args, now)
    }

    /// Git against the store.
    fn store_git(&self, args: &[&str], index: Option<&Path>, input: Option<&[u8]>) -> String {
        let store = self.store();
        let mut full = vec!["--git-dir", store.to_str().expect("UTF-8 store")];
        full.extend_from_slice(args);
        let output = git(&full, &self.root, index, input);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// The object ID `refs/locks/state` names, if any.
    fn root_oid(&self) -> Option<String> {
        let store = self.store();
        let output = git(
            &[
                "--git-dir",
                store.to_str().expect("UTF-8 store"),
                "rev-parse",
                "-q",
                "--verify",
                "refs/locks/state",
            ],
            &self.root,
            None,
            None,
        );
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// The entry names of the state root; none without a root.
    fn entries(&self) -> Vec<String> {
        if self.root_oid().is_none() {
            return Vec::new();
        }
        self.store_git(
            &["ls-tree", "-r", "--name-only", "refs/locks/state"],
            None,
            None,
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    /// The `jobs/` and `paths/` entries of the state root; directory tokens
    /// outlive the reservations that made them.
    fn reservations(&self) -> Vec<String> {
        self.entries()
            .into_iter()
            .filter(|entry| entry.starts_with("jobs/") || entry.starts_with("paths/"))
            .collect()
    }

    /// Publish a successor root with `entry` holding `bytes`.
    fn replace_entry(&self, entry: &str, bytes: &[u8]) {
        let index = self.root.join("fixture-index");
        let _ = fs::remove_file(&index);
        self.store_git(&["read-tree", "refs/locks/state"], Some(&index), None);
        let oid = self.store_git(&["hash-object", "-w", "--stdin"], None, Some(bytes));
        let line = format!("100644 {oid}\t{entry}\n");
        self.store_git(
            &["update-index", "--index-info"],
            Some(&index),
            Some(line.as_bytes()),
        );
        let tree = self.store_git(&["write-tree"], Some(&index), None);
        self.store_git(&["update-ref", "refs/locks/state", &tree], None, None);
        let _ = fs::remove_file(&index);
    }

    /// Keep a reflog of `refs/locks/state` from now on, so a test can count
    /// root updates.
    fn log_root_updates(&self) {
        self.store_git(&["config", "core.logAllRefUpdates", "always"], None, None);
        let log = self.store().join("logs/refs/locks/state");
        fs::create_dir_all(log.parent().expect("a parent")).expect("create the log directory");
        fs::write(&log, b"").expect("create the reflog");
    }

    /// The number of root updates logged since [`Self::log_root_updates`].
    fn root_updates(&self) -> usize {
        fs::read_to_string(self.store().join("logs/refs/locks/state"))
            .expect("read the reflog")
            .lines()
            .count()
    }

    /// The reference's `doctor` prints only its summary, with no findings.
    fn assert_healthy(&self, case: &str) {
        let doctor = self.run(Program::Reference, &["doctor"], NOW);
        let text = String::from_utf8_lossy(&doctor.stdout);
        assert!(
            doctor.status.success()
                && text.lines().count() == 1
                && text.contains(",\"findings\":0,\"healthy\":true,")
                && doctor.stderr.is_empty(),
            "{case}: doctor: {doctor:?}"
        );
    }

    /// The reference's `show` of `job`.
    fn show(&self, job: &str, now: u64) -> String {
        self.reference(&["show", "--job", job], now)
    }
}

/// `text` with the value of every `"record":"..."` and `"acquisition":"..."`
/// replaced, since each implementation draws its own acquisition IDs.
fn masked(text: &[u8]) -> String {
    let mut text = String::from_utf8(text.to_vec()).expect("UTF-8 output");
    for key in ["\"record\":\"", "\"acquisition\":\""] {
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(at) = rest.find(key) {
            let (before, after) = rest.split_at(at + key.len());
            out.push_str(before);
            out.push('*');
            rest = &after[after.find('"').expect("a closed string")..];
        }
        out.push_str(rest);
        text = out;
    }
    text
}

/// The value of `"key":"..."` in `line`.
fn field(line: &str, key: &str) -> String {
    let marker = format!("\"{key}\":\"");
    let rest = &line[line
        .find(&marker)
        .unwrap_or_else(|| panic!("{key} in {line}"))
        + marker.len()..];
    rest[..rest.find('"').expect("closed")].to_owned()
}

/// One invocation: its arguments and lease clock.
struct Step {
    args: &'static [&'static str],
    now: u64,
}

const fn at(args: &'static [&'static str]) -> Step {
    Step { args, now: NOW }
}

const fn later(args: &'static [&'static str], seconds: u64) -> Step {
    Step {
        args,
        now: NOW + seconds,
    }
}

struct Case {
    name: &'static str,
    setup: &'static [Step],
    step: Step,
    exit: i32,
    /// Whether the step publishes a new root.
    publishes: bool,
}

/// `a` holds two paths for 100 s; `b` is its child and `c` its grandchild,
/// both for 1000 s; `x` is unrelated.
const CLAIM_A: Step = at(&[
    "claim", "--job", "a", "--holder", "h", "--ttl", "100", "src/a", "doc/a",
]);
const CLAIM_B: Step = at(&[
    "claim", "--job", "b", "--holder", "h", "--ttl", "1000", "--parent", "a", "src/b",
]);
const CLAIM_C: Step = at(&[
    "claim", "--job", "c", "--holder", "h", "--ttl", "1000", "--parent", "b", "src/c",
]);
const CLAIM_X: Step = at(&[
    "claim", "--job", "x", "--holder", "hx", "--ttl", "50", "src/x",
]);
const FAMILY: &[Step] = &[CLAIM_A, CLAIM_B, CLAIM_C];

const CASES: &[Case] = &[
    Case {
        name: "extend a live reservation",
        setup: &[CLAIM_A],
        step: later(&["extend", "--job", "a", "--ttl", "500"], 10),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "extend with a shorter TTL shortens the lease",
        setup: &[CLAIM_A],
        step: at(&["extend", "--job", "a", "--ttl", "5"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "extend one second before expiry",
        setup: &[CLAIM_A],
        step: later(&["extend", "--job", "a", "--ttl", "60"], 99),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "extend at exact expiry equality",
        setup: &[CLAIM_A],
        step: later(&["extend", "--job", "a", "--ttl", "60"], 100),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "extend a missing job",
        setup: &[CLAIM_A],
        step: at(&["extend", "--job", "zzz", "--ttl", "60"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "extend under another acquisition",
        setup: &[CLAIM_A],
        step: at(&[
            "extend",
            "--job",
            "a",
            "--ttl",
            "60",
            "--acquisition",
            "someone-else",
        ]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "the acquisition guard is checked before liveness",
        setup: &[CLAIM_A],
        step: later(
            &[
                "extend",
                "--job",
                "a",
                "--ttl",
                "60",
                "--acquisition",
                "someone-else",
            ],
            200,
        ),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "extend a child leaves its family",
        setup: FAMILY,
        step: at(&["extend", "--job", "b", "--ttl", "30"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release one job",
        setup: &[CLAIM_A, CLAIM_X],
        step: at(&["release", "--job", "a"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release a missing job",
        setup: &[CLAIM_A],
        step: at(&["release", "--job", "zzz"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "release the same job twice",
        setup: &[CLAIM_A],
        step: at(&["release", "--job", "a", "--job", "a"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release a parent with its children and grandchildren",
        setup: FAMILY,
        step: at(&["release", "--job", "a"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release a child, then its parent",
        setup: FAMILY,
        step: at(&["release", "--job", "b", "--job", "a"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release an expired job",
        setup: &[CLAIM_A],
        step: later(&["release", "--job", "a"], 500),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release under another record",
        setup: &[CLAIM_A],
        step: at(&[
            "release",
            "--job",
            "a",
            "--record",
            "0000000000000000000000000000000000000000",
        ]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "a guard applies only to the job before it",
        setup: &[CLAIM_A, CLAIM_X],
        step: at(&[
            "release",
            "--job",
            "a",
            "--acquisition",
            "someone-else",
            "--job",
            "x",
            "--job",
            "zzz",
        ]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "sweep with nothing expired",
        setup: &[CLAIM_A, CLAIM_X],
        step: at(&["sweep"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "sweep an empty store",
        setup: &[],
        step: at(&["sweep"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "sweep at exact expiry equality",
        setup: &[CLAIM_A, CLAIM_X],
        step: later(&["sweep"], 50),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "sweep an expired parent with its live children",
        setup: &[CLAIM_A, CLAIM_B, CLAIM_C, CLAIM_X],
        step: later(&["sweep"], 100),
        exit: 0,
        publishes: true,
    },
];

#[test]
fn lifecycle_commands_match_the_reference() {
    for case in CASES {
        let reference = Fixture::new();
        let preview = Fixture::new();
        for step in case.setup {
            reference.reference(step.args, step.now);
            preview.reference(step.args, step.now);
        }
        let before = preview.root_oid();
        let expected = reference.run(Program::Reference, case.step.args, case.step.now);
        let got = preview.run(Program::Preview, case.step.args, case.step.now);
        let name = case.name;
        assert_eq!(
            expected.status.code(),
            Some(case.exit),
            "{name}: reference: {expected:?}"
        );
        assert_eq!(
            got.status.code(),
            Some(case.exit),
            "{name}: preview: {got:?}"
        );
        assert_eq!(
            masked(&got.stdout),
            masked(&expected.stdout),
            "{name}: stdout"
        );
        assert_eq!(
            masked(&got.stderr),
            masked(&expected.stderr),
            "{name}: stderr"
        );
        if case.publishes {
            assert_ne!(preview.root_oid(), before, "{name}: published");
        } else {
            assert_eq!(preview.root_oid(), before, "{name}: nothing published");
        }
        assert_eq!(preview.entries(), reference.entries(), "{name}: entries");
        preview.assert_healthy(name);
        let list = |fixture: &Fixture| {
            masked(
                fixture
                    .reference(&["list", "--no-init"], case.step.now)
                    .as_bytes(),
            )
        };
        assert_eq!(list(&preview), list(&reference), "{name}: list");
    }
}

/// The exact lines of the edge cases the issue names, from the preview.
#[test]
fn renewal_edges_print_the_reference_lines() {
    let fixture = Fixture::new();
    fixture.reference(CLAIM_A.args, NOW);
    let root = fixture.root_oid();
    let equal = fixture.run(
        Program::Preview,
        &["extend", "--job", "a", "--ttl", "60"],
        NOW + 100,
    );
    assert_eq!(equal.status.code(), Some(1), "{equal:?}");
    assert!(equal.stdout.is_empty(), "{equal:?}");
    assert_eq!(
        String::from_utf8_lossy(&equal.stderr),
        "{\"event\":\"refused\",\"reason\":\"expired\",\"job\":\"a\"}\n"
    );
    assert_eq!(fixture.root_oid(), root, "expired: root unchanged");
    let shorter = fixture.ok(
        Program::Preview,
        &["extend", "--job", "a", "--ttl", "5"],
        NOW + 1,
    );
    assert_eq!(
        shorter,
        format!(
            "{{\"event\":\"extended\",\"job\":\"a\",\"expires\":{}}}\n",
            NOW + 6
        )
    );
    assert!(
        fixture
            .show("a", NOW + 1)
            .contains(&format!("\"expires\":{},", NOW + 6)),
        "shortened"
    );
    let missing = fixture.run(
        Program::Preview,
        &["extend", "--job", "zzz", "--ttl", "5"],
        NOW,
    );
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&missing.stderr),
        "{\"event\":\"missing\",\"job\":\"zzz\"}\n"
    );
}

/// A reservation claimed by one implementation is extended and then
/// released by the other under `--acquisition`, and the reverse; the
/// acquisition ID survives the renewal and the record ID changes.
#[test]
fn reservations_renew_and_release_across_implementations() {
    for claimer in [Program::Reference, Program::Preview] {
        let other = claimer.other();
        let fixture = Fixture::new();
        let claimed = fixture.ok(
            claimer,
            &["claim", "--job", "j", "--holder", "h", "--ttl", "60", "p"],
            NOW,
        );
        let acquisition = field(&claimed, "acquisition");
        let record = field(&claimed, "record");
        let extended = fixture.ok(
            other,
            &[
                "extend",
                "--job",
                "j",
                "--ttl",
                "600",
                "--acquisition",
                &acquisition,
            ],
            NOW + 30,
        );
        assert_eq!(
            extended,
            format!(
                "{{\"event\":\"extended\",\"job\":\"j\",\"expires\":{}}}\n",
                NOW + 630
            ),
            "{claimer:?}"
        );
        let shown = fixture.show("j", NOW + 30);
        assert_eq!(field(&shown, "acquisition"), acquisition, "{claimer:?}");
        assert_ne!(field(&shown, "record"), record, "{claimer:?}");
        fixture.assert_healthy("extended");
        let released = fixture.ok(
            other,
            &["release", "--job", "j", "--acquisition", &acquisition],
            NOW + 30,
        );
        assert_eq!(
            released, "{\"event\":\"released\",\"job\":\"j\",\"paths\":1}\n",
            "{claimer:?}"
        );
        assert!(fixture.entries().is_empty(), "{claimer:?}");
        fixture.assert_healthy("released");
    }
}

/// `--record` and `--acquisition` are compared independently, both must
/// match, and each guards only the `--job` before it.
#[test]
fn release_guards_are_independent_and_per_job() {
    let fixture = Fixture::new();
    let a = fixture.reference(
        &["claim", "--job", "a", "--holder", "h", "--ttl", "60", "pa"],
        NOW,
    );
    fixture.reference(
        &["claim", "--job", "b", "--holder", "h", "--ttl", "60", "pb"],
        NOW,
    );
    let record = field(&a, "record");
    let acquisition = field(&a, "acquisition");
    let root = fixture.root_oid();
    let refused = fixture.ok(
        Program::Preview,
        &[
            "release",
            "--job",
            "a",
            "--record",
            &record,
            "--acquisition",
            "someone-else",
        ],
        NOW,
    );
    assert_eq!(
        refused,
        "{\"event\":\"nothing\",\"job\":\"a\",\"reason\":\"superseded\"}\n"
    );
    assert_eq!(
        fixture.root_oid(),
        root,
        "a refused release changes nothing"
    );
    let released = fixture.ok(
        Program::Preview,
        &[
            "release",
            "--job",
            "a",
            "--acquisition",
            &acquisition,
            "--job",
            "b",
        ],
        NOW,
    );
    assert_eq!(
        released,
        "{\"event\":\"released\",\"job\":\"a\",\"paths\":1}\n{\"event\":\"released\",\"job\":\"b\",\"paths\":1}\n"
    );
    assert!(fixture.entries().is_empty());
}

#[test]
fn release_counts_each_path_once_for_a_record_with_a_repeated_line() {
    let mut results = Vec::new();
    for format in ["sha1", "sha256"] {
        for program in [Program::Reference, Program::Preview] {
            let fixture = Fixture::new();
            fixture.store_git(
                &["init", "-q", "--bare", &format!("--object-format={format}")],
                None,
                None,
            );
            assert_eq!(
                fixture.store_git(&["rev-parse", "--show-object-format"], None, None),
                format
            );
            fixture.reference(
                &[
                    "claim", "--job", "repeated", "--holder", "alice", "a b.md", "c.md",
                ],
                NOW,
            );
            fixture.reference(
                &["claim", "--job", "keep", "--holder", "bob", "keep.md"],
                NOW,
            );
            let record = fixture.store_git(&["show", "refs/locks/state:jobs/repeated"], None, None);
            let repeated = format!("{record}\na b.md\n");
            fixture.replace_entry("jobs/repeated", repeated.as_bytes());
            for path in ["a b.md", "c.md"] {
                let hash =
                    fixture.store_git(&["hash-object", "--stdin"], None, Some(path.as_bytes()));
                fixture.replace_entry(&format!("paths/{hash}"), repeated.as_bytes());
            }
            let keep = fixture.store_git(
                &["ls-tree", "-r", "refs/locks/state", "jobs/keep"],
                None,
                None,
            );
            let output = fixture.run(program, &["release", "--job", "repeated"], NOW);
            assert!(
                output.status.success() && output.stderr.is_empty(),
                "{format} {program:?}: {output:?}"
            );
            let keep_hash = fixture.store_git(&["hash-object", "--stdin"], None, Some(b"keep.md"));
            assert_eq!(
                fixture.reservations(),
                ["jobs/keep", &format!("paths/{keep_hash}")]
            );
            assert_eq!(
                fixture.store_git(
                    &["ls-tree", "-r", "refs/locks/state", "jobs/keep"],
                    None,
                    None
                ),
                keep
            );
            fixture.assert_healthy("release with a repeated path");
            results.push((
                format,
                program,
                String::from_utf8(output.stdout).expect("UTF-8"),
            ));
        }
    }
    let actual: Vec<_> = results
        .iter()
        .map(|(format, program, line)| (*format, *program, line.as_str()))
        .collect();
    let expected = "{\"event\":\"released\",\"job\":\"repeated\",\"paths\":2}\n";
    assert_eq!(
        actual,
        [
            ("sha1", Program::Reference, expected),
            ("sha1", Program::Preview, expected),
            ("sha256", Program::Reference, expected),
            ("sha256", Program::Preview, expected),
        ]
    );
}

/// A family release and a sweep of an expired parent with live children
/// each take one root update in the preview, with the reference's lines.
#[test]
fn family_cascades_publish_one_root_update() {
    for (args, now) in [
        (&["release", "--job", "a"][..], NOW),
        (&["sweep"], NOW + 100),
    ] {
        let reference = Fixture::new();
        let preview = Fixture::new();
        for fixture in [&reference, &preview] {
            for step in FAMILY {
                fixture.reference(step.args, step.now);
            }
            fixture.log_root_updates();
        }
        let expected = reference.reference(args, now);
        let got = preview.ok(Program::Preview, args, now);
        assert_eq!(got, expected, "{args:?}");
        assert!(got.contains(",\"cascaded\":[\"b\",\"c\"]}"), "{got}");
        assert_eq!(preview.root_updates(), 1, "{args:?}");
        assert!(preview.reservations().is_empty(), "{args:?}");
    }
}

/// A malformed lock record is `store-read`, exit 2, for every command, and
/// changes nothing.
#[test]
fn a_malformed_record_is_store_read() {
    let fixture = Fixture::new();
    fixture.reference(CLAIM_A.args, NOW);
    fixture.replace_entry("jobs/a", b"schema: git-locks/1\njob: a\n");
    let root = fixture.root_oid();
    for args in [
        &["extend", "--job", "a", "--ttl", "60"][..],
        &["release", "--job", "a"],
        &["sweep"],
    ] {
        for program in [Program::Reference, Program::Preview] {
            let output = fixture.run(program, args, NOW + 500);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                output.status.code(),
                Some(2),
                "{program:?} {args:?}: {output:?}"
            );
            assert!(
                stderr.starts_with("{\"event\":\"error\",\"reason\":\"store-read\""),
                "{program:?} {args:?}: {stderr}"
            );
            assert!(output.stdout.is_empty(), "{program:?} {args:?}");
            assert_eq!(fixture.root_oid(), root, "{program:?} {args:?}");
        }
    }
}

/// Concurrent renewals and guarded releases of one job from both
/// implementations: exactly one release wins, every renewal either extends
/// or finds the job missing, and the released acquisition never reappears.
#[test]
fn concurrent_renewals_and_releases_never_revive_a_release() {
    for round in 0..3_usize {
        let fixture = Arc::new(Fixture::new());
        let claimed = fixture.reference(
            &[
                "claim", "--job", "j", "--holder", "h", "--ttl", "60", "p", "q",
            ],
            NOW,
        );
        let acquisition = field(&claimed, "acquisition");
        let start = Arc::new(Barrier::new(8));
        let workers: Vec<_> = (0..8_usize)
            .map(|n| {
                let fixture = Arc::clone(&fixture);
                let start = Arc::clone(&start);
                let acquisition = acquisition.clone();
                let program = if (n + round) % 2 == 0 {
                    Program::Preview
                } else {
                    Program::Reference
                };
                std::thread::spawn(move || {
                    let releases = n < 2;
                    let args: Vec<&str> = if releases {
                        vec!["release", "--job", "j", "--acquisition", &acquisition]
                    } else {
                        vec![
                            "extend",
                            "--job",
                            "j",
                            "--ttl",
                            "300",
                            "--acquisition",
                            &acquisition,
                        ]
                    };
                    start.wait();
                    let output = fixture.run(program, &args, NOW);
                    (program, releases, output)
                })
            })
            .collect();
        let outputs: Vec<(Program, bool, Output)> = workers
            .into_iter()
            .map(|worker| worker.join().expect("a worker"))
            .collect();
        let mut released = 0_usize;
        for (program, releases, output) in &outputs {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            if *releases {
                assert_eq!(output.status.code(), Some(0), "{program:?}: {output:?}");
                if stdout == "{\"event\":\"released\",\"job\":\"j\",\"paths\":2}\n" {
                    released += 1;
                } else {
                    assert_eq!(
                        stdout, "{\"event\":\"nothing\",\"job\":\"j\"}\n",
                        "{program:?}: {output:?}"
                    );
                }
            } else if output.status.success() {
                assert_eq!(
                    stdout,
                    format!(
                        "{{\"event\":\"extended\",\"job\":\"j\",\"expires\":{}}}\n",
                        NOW + 300
                    ),
                    "{program:?}: {output:?}"
                );
            } else {
                assert_eq!(output.status.code(), Some(1), "{program:?}: {output:?}");
                assert_eq!(
                    stderr, "{\"event\":\"missing\",\"job\":\"j\"}\n",
                    "{program:?}: {output:?}"
                );
            }
        }
        assert_eq!(released, 1, "round {round}: {outputs:?}");
        assert!(fixture.entries().is_empty(), "round {round}");
        fixture.assert_healthy("after the race");
    }
}

#[test]
fn lifecycle_acquisition_guard_is_rechecked_after_a_lost_publication() {
    for program in [Program::Reference, Program::Preview] {
        for verb in ["extend", "release"] {
            let fixture = Fixture::new();
            let original = fixture.reference(CLAIM_A.args, NOW);
            let original = field(&original, "acquisition");
            let mut args = vec![verb, "--job", "a", "--acquisition", &original];
            if verb == "extend" {
                args.extend(["--ttl", "500"]);
            }
            let gate = fixture.root.join("before-commit");
            let ready = fixture.root.join("before-commit.ready");
            assert!(
                Command::new("mkfifo")
                    .arg(&ready)
                    .status()
                    .expect("mkfifo")
                    .success()
            );
            let paused = fixture
                .command(program, &args, NOW)
                .env("GIT_LOCKS_PAUSE_BEFORE_COMMIT", &gate)
                .spawn()
                .expect("start guarded lifecycle command");
            let announcement = fs::read_to_string(&ready).expect("read commit gate");
            fs::remove_file(&ready).expect("remove commit announcement FIFO");
            let replaced = fixture.reference(CLAIM_A.args, NOW + 1);
            let replacement_root = fixture.root_oid();
            fs::write(&gate, b"").expect("release commit gate");
            let output = paused.wait_with_output().expect("collect lifecycle output");
            assert_eq!(announcement, "ready\n");
            assert_ne!(field(&replaced, "acquisition"), original);
            let (status, stdout, stderr) = if verb == "extend" {
                (
                    1,
                    "",
                    "{\"event\":\"refused\",\"reason\":\"superseded\",\"job\":\"a\"}\n",
                )
            } else {
                (
                    0,
                    "{\"event\":\"nothing\",\"job\":\"a\",\"reason\":\"superseded\"}\n",
                    "",
                )
            };
            assert_eq!(
                output.status.code(),
                Some(status),
                "{program:?}: {output:?}"
            );
            assert_eq!(
                (output.stdout.as_slice(), output.stderr.as_slice()),
                (stdout.as_bytes(), stderr.as_bytes()),
                "{program:?} {verb}"
            );
            assert_eq!(fixture.root_oid(), replacement_root, "{program:?} {verb}");
            fixture.assert_healthy("after a guarded lifecycle replan");
        }
    }
}

#[test]
fn extend_ttl_overflow_preserves_the_preview_store() {
    let fixture = Fixture::new();
    fixture.reference(CLAIM_A.args, NOW);
    let original = fixture.root_oid();
    let output = fixture.run(
        Program::Preview,
        &["extend", "--job", "a", "--ttl", "9223372036854775807"],
        NOW,
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 diagnostic");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(field(&stderr, "reason"), "usage", "{stderr}");
    assert_eq!(fixture.root_oid(), original);
}

/// A sweep whose expired reservation is replaced between its read and its
/// publication sweeps nothing, exits 0, and reports the job it skipped on
/// stderr, as the reference does. The sweep pauses at its read gate, whose
/// `.ready` FIFO announces the pause; removing the FIFO lets the retry pass
/// the gate again without a reader. The replacement is live in one round and
/// itself expired at the sweep's clock in the other: either way it is not the
/// lock the sweep saw expire, so it is kept and only reported.
#[test]
fn a_sweep_reports_a_reservation_replaced_underneath() {
    // (replacement clock, its TTL): live until NOW + 600, or expired at NOW + 60.
    let rounds = [(NOW + 100, 500_u64), (NOW + 50, 10)];
    for (program, (at, ttl)) in [Program::Reference, Program::Preview]
        .into_iter()
        .flat_map(|program| rounds.map(|round| (program, round)))
    {
        let fixture = Fixture::new();
        fixture.reference(
            &[
                "claim", "--job", "renew", "--holder", "h", "--ttl", "10", "r.md",
            ],
            NOW,
        );
        let gate = fixture.root.join("gate");
        let ready = fixture.root.join("gate.ready");
        let made = Command::new("mkfifo")
            .arg(&ready)
            .status()
            .expect("run mkfifo");
        assert!(made.success(), "mkfifo");
        let sweep = fixture
            .command(program, &["sweep"], NOW + 100)
            .env("GIT_LOCKS_PAUSE_AFTER_READ", &gate)
            .spawn()
            .expect("spawn the sweep");
        let announced = fs::read_to_string(&ready).expect("read the gate announcement");
        assert_eq!(announced, "ready\n", "{program:?}");
        fs::remove_file(&ready).expect("remove the FIFO");
        let ttl_text = ttl.to_string();
        fixture.reference(
            &[
                "claim", "--job", "renew", "--holder", "h", "--ttl", &ttl_text, "r.md",
            ],
            at,
        );
        let replacement = fixture.show("renew", at);
        fs::write(&gate, b"").expect("open the gate");
        let output = sweep.wait_with_output().expect("wait for the sweep");
        assert_eq!(output.status.code(), Some(0), "{program:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{program:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "{\"event\":\"skipped\",\"job\":\"renew\",\"reason\":\"changed underneath\"}\n",
            "{program:?}"
        );
        assert_eq!(
            field(&fixture.show("renew", at), "record"),
            field(&replacement, "record"),
            "{program:?} {ttl}: the replacement survives"
        );
        assert!(
            replacement.contains(&format!("\"expires\":{},", at + ttl)),
            "{replacement}"
        );
    }
}
