//! `git-locks-preview claim` and `batch` beside the Bash reference
//! (git-stunts/locks#150). Each case builds the same store twice through
//! `bin/git-locks`, runs the step with the reference on one and the preview
//! on the other, and requires the same exit status and lines, with record
//! IDs and acquisition IDs masked; the reference must then read the
//! preview's store as healthy and list it as it lists its own. The name
//! catalogue of `docs/contract.md#key-grammar`, a record the reference
//! extends and releases, ten concurrent claims of one path, and a store
//! whose objects cannot be written complete it. Every clock is
//! `GIT_LOCKS_NOW`; no test sleeps or measures time.

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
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

/// A subject repository and its store under a private directory, removed
/// when dropped.
struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // A read-only case may leave directories without write permission.
        for path in walk(&self.root) {
            if path.is_dir() {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Every path below `path`, without following symbolic links.
fn walk(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    while let Some(next) = pending.pop() {
        if fs::symlink_metadata(&next).is_ok_and(|metadata| metadata.is_dir())
            && let Ok(entries) = fs::read_dir(&next)
        {
            pending.extend(entries.filter_map(Result::ok).map(|entry| entry.path()));
        }
        out.push(next);
    }
    out.sort();
    out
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

fn git(args: &[&str], cwd: &Path) -> Output {
    Command::new("git")
        .env_clear()
        .envs(base_environment())
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run git")
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-claim-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        let fixture = Self { root };
        let init = git(&["init", "-q", "-b", "main"], &fixture.subject());
        assert!(init.status.success(), "{init:?}");
        fixture
    }

    fn subject(&self) -> PathBuf {
        self.root.join("subject")
    }

    fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    /// `program ARGS` in the subject with `input` on stdin at lease clock `now`.
    fn run(&self, program: Program, args: &[&str], input: &str, now: u64) -> Output {
        let mut command = match program {
            Program::Preview => Command::new(PREVIEW),
            Program::Reference => {
                let mut bash = Command::new("bash");
                bash.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"));
                bash
            }
        };
        let mut child = command
            .env_clear()
            .envs(base_environment())
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", now.to_string())
            .env("GIT_LOCKS_STORE", self.store())
            .args(args)
            .current_dir(self.subject())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("run a CLI");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
        child.wait_with_output().expect("wait for a CLI")
    }

    /// The reference must succeed.
    fn reference(&self, args: &[&str], now: u64) -> String {
        let output = self.run(Program::Reference, args, "", now);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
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
        );
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// Every file under the store's object directory.
    fn objects(&self) -> Vec<PathBuf> {
        walk(&self.store().join("objects"))
            .into_iter()
            .filter(|path| path.is_file())
            .collect()
    }

    /// The reference's `doctor` prints only its summary, with no findings.
    fn assert_healthy(&self, case: &str) {
        let doctor = self.run(Program::Reference, &["doctor"], "", NOW);
        let text = String::from_utf8_lossy(&doctor.stdout);
        assert!(
            doctor.status.success()
                && text.lines().count() == 1
                && text.contains(",\"findings\":0,\"healthy\":true,")
                && doctor.stderr.is_empty(),
            "{case}: doctor: {doctor:?}"
        );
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

/// One invocation: its arguments, stdin and lease clock.
struct Step {
    args: &'static [&'static str],
    input: &'static str,
    now: u64,
}

const fn at(args: &'static [&'static str]) -> Step {
    Step {
        args,
        input: "",
        now: NOW,
    }
}

const fn batch(input: &'static str) -> Step {
    Step {
        args: &["batch"],
        input,
        now: NOW,
    }
}

struct Case {
    name: &'static str,
    setup: &'static [Step],
    step: Step,
    exit: i32,
}

const LONG: &str = "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";

const CASES: &[Case] = &[
    Case {
        name: "a free path",
        setup: &[],
        step: at(&["claim", "--job", "j", "--holder", "h", "a.md"]),
        exit: 0,
    },
    Case {
        name: "the largest TTL the clock allows",
        setup: &[],
        step: at(&[
            "claim",
            "--job",
            "j",
            "--holder",
            "h",
            "--ttl",
            "9223372036853775807",
            "a",
        ]),
        exit: 0,
    },
    Case {
        name: "a batch record with the largest TTL the clock allows",
        setup: &[],
        step: batch("job: b1\nholder: h\nttl: 9223372036853775807\npaths:\nx\n"),
        exit: 0,
    },
    Case {
        name: "a UTF-8 holder, a zero-padded TTL and glob characters as literal paths",
        setup: &[],
        step: at(&[
            "claim",
            "--job",
            "j",
            "--holder",
            "héloïse",
            "--ttl",
            "010",
            "*.md",
            "a?",
            "src/",
        ]),
        exit: 0,
    },
    Case {
        name: "a note, repeated and unnormalized paths",
        setup: &[],
        step: at(&[
            "claim", "--job", "j", "--holder", "h é", "--note", "n \"q\"", "--ttl", "60", "./b//c",
            "a", "a", "src/",
        ]),
        exit: 0,
    },
    Case {
        name: "a path a live lock holds",
        setup: &[at(&[
            "claim", "--job", "o", "--holder", "x", "--note", "n", "a",
        ])],
        step: at(&["claim", "--job", "j", "--holder", "h", "a", "b"]),
        exit: 1,
    },
    Case {
        name: "a prefix over a live lock",
        setup: &[at(&["claim", "--job", "o", "--holder", "x", "src/a.rs"])],
        step: at(&["claim", "--job", "j", "--holder", "h", "src/"]),
        exit: 1,
    },
    Case {
        name: "a path under a live prefix",
        setup: &[at(&["claim", "--job", "o", "--holder", "x", "src/"])],
        step: at(&["claim", "--job", "j", "--holder", "h", "src/a/b.rs"]),
        exit: 1,
    },
    Case {
        name: "an expired lock in the way is evicted with its child",
        setup: &[
            at(&["claim", "--job", "o", "--holder", "x", "--ttl", "10", "a"]),
            at(&[
                "claim", "--job", "c", "--holder", "x", "--ttl", "10", "--parent", "o", "q",
            ]),
        ],
        step: Step {
            args: &["claim", "--job", "j", "--holder", "h", "a"],
            input: "",
            now: NOW + 10,
        },
        exit: 0,
    },
    Case {
        name: "a re-claim replaces the path set",
        setup: &[at(&["claim", "--job", "j", "--holder", "h", "a", "b"])],
        step: at(&["claim", "--job", "j", "--holder", "h", "b", "c"]),
        exit: 0,
    },
    Case {
        name: "a re-claim with a stored descendant",
        setup: &[
            at(&["claim", "--job", "p", "--holder", "h", "a"]),
            at(&["claim", "--job", "c", "--holder", "h", "--parent", "p", "b"]),
        ],
        step: at(&["claim", "--job", "p", "--holder", "h", "a"]),
        exit: 1,
    },
    Case {
        name: "a live parent with the same holder",
        setup: &[at(&["claim", "--job", "p", "--holder", "h", "a"])],
        step: at(&["claim", "--job", "c", "--holder", "h", "--parent", "p", "b"]),
        exit: 0,
    },
    Case {
        name: "a parent with another holder",
        setup: &[at(&["claim", "--job", "p", "--holder", "h", "a"])],
        step: at(&["claim", "--job", "c", "--holder", "x", "--parent", "p", "b"]),
        exit: 1,
    },
    Case {
        name: "a missing parent",
        setup: &[],
        step: at(&["claim", "--job", "c", "--holder", "h", "--parent", "p", "b"]),
        exit: 1,
    },
    Case {
        name: "a parent expiring at the claim's clock",
        setup: &[at(&[
            "claim", "--job", "p", "--holder", "h", "--ttl", "5", "a",
        ])],
        step: Step {
            args: &["claim", "--job", "c", "--holder", "h", "--parent", "p", "b"],
            input: "",
            now: NOW + 5,
        },
        exit: 1,
    },
    Case {
        name: "a parent cycle",
        setup: &[
            at(&["claim", "--job", "p", "--holder", "h", "a"]),
            at(&["claim", "--job", "c", "--holder", "h", "--parent", "p", "b"]),
        ],
        step: at(&["claim", "--job", "p", "--holder", "h", "--parent", "c", "a"]),
        exit: 1,
    },
    Case {
        name: "a job is its own parent",
        setup: &[],
        step: at(&["claim", "--job", "p", "--holder", "h", "--parent", "p", "a"]),
        exit: 1,
    },
    Case {
        name: "names Git refs could not hold",
        setup: &[at(&["claim", "--job", "a..b", "--holder", "h", "p"])],
        step: at(&[
            "claim", "--job", "a.lock", "--holder", "h", "--parent", "a..b", "q",
        ]),
        exit: 0,
    },
    Case {
        name: "a trailing dot",
        setup: &[],
        step: at(&["claim", "--job", "a.", "--holder", "h", "p"]),
        exit: 0,
    },
    Case {
        name: "a 256-byte name",
        setup: &[],
        step: at(&["claim", "--job", LONG, "--holder", "h", "p"]),
        exit: 0,
    },
    Case {
        name: "Build after build",
        setup: &[at(&["claim", "--job", "build", "--holder", "h", "p1"])],
        step: at(&["claim", "--job", "Build", "--holder", "h", "p2"]),
        exit: 0,
    },
    Case {
        name: "a batch of independent records",
        setup: &[],
        step: batch(
            "job: a\nholder: h\nnote: one\npaths:\nx\ny\n\njob: b\nholder: h\nttl: 30\npaths:\nz/\n",
        ),
        exit: 0,
    },
    Case {
        name: "a batch whose second record conflicts with the first",
        setup: &[at(&["claim", "--job", "s", "--holder", "h", "seed"])],
        step: batch("job: a\nholder: h\npaths:\nsrc/\n\njob: b\nholder: h\npaths:\nsrc/a.rs\n"),
        exit: 1,
    },
    Case {
        name: "a batch with a parent declared earlier in it",
        setup: &[],
        step: batch("job: p\nholder: h\npaths:\na\n\njob: c\nholder: h\nparent: p\npaths:\nb\n"),
        exit: 0,
    },
    Case {
        name: "a batch child with another holder than its batch parent",
        setup: &[],
        step: batch("job: p\nholder: h\npaths:\na\n\njob: c\nholder: x\nparent: p\npaths:\nb\n"),
        exit: 1,
    },
    Case {
        name: "a batch whose record meets a live lock",
        setup: &[at(&["claim", "--job", "o", "--holder", "x", "b"])],
        step: batch("job: a\nholder: h\npaths:\na\n\njob: c\nholder: h\npaths:\nb\n"),
        exit: 1,
    },
    Case {
        name: "a batch re-claiming a stored job under a stored parent",
        setup: &[
            at(&["claim", "--job", "p", "--holder", "h", "a"]),
            at(&["claim", "--job", "c", "--holder", "h", "b"]),
        ],
        step: batch("job: c\nholder: h\nparent: p\npaths:\nb\nd\n"),
        exit: 0,
    },
];

#[test]
fn claims_and_batches_match_the_reference() {
    for case in CASES {
        let reference = Fixture::new();
        let preview = Fixture::new();
        for step in case.setup {
            reference.reference(step.args, step.now);
            preview.reference(step.args, step.now);
        }
        let before = preview.root_oid();
        let expected = reference.run(
            Program::Reference,
            case.step.args,
            case.step.input,
            case.step.now,
        );
        let got = preview.run(
            Program::Preview,
            case.step.args,
            case.step.input,
            case.step.now,
        );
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
        if case.exit == 0 {
            assert_ne!(preview.root_oid(), before, "{name}: published");
        } else {
            assert_eq!(preview.root_oid(), before, "{name}: nothing published");
        }
        preview.assert_healthy(name);
        assert_eq!(
            masked(preview.reference(&["list"], case.step.now).as_bytes()),
            masked(reference.reference(&["list"], case.step.now).as_bytes()),
            "{name}: list"
        );
    }
}

/// `--note -h` is the note `-h` (`F-claim-note-dash-h`); the Bash reference
/// prints the claim synopsis instead, a registered difference, so this case
/// is not in the parity table.
#[test]
fn a_note_that_looks_like_an_option_is_a_note() {
    let fixture = Fixture::new();
    let output = fixture.run(
        Program::Preview,
        &["claim", "--job", "j", "--holder", "h", "--note", "-h", "p"],
        "",
        NOW,
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        masked(&output.stdout),
        "{\"event\":\"claimed\",\"job\":\"j\",\"holder\":\"h\",\"note\":\"-h\",\"claimed\":1000000,\"expires\":1014400,\"paths\":[\"p\"],\"record\":\"*\",\"acquisition\":\"*\"}\n"
    );
    fixture.assert_healthy("a note -h");
}

/// The catalogue's refused names: each is a usage error, exit 2, with the
/// root and the object store untouched.
#[test]
fn refused_names_change_nothing() {
    let fixture = Fixture::new();
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "s"], NOW);
    let root = fixture.root_oid();
    let objects = fixture.objects();
    let refused: &[&[&str]] = &[
        &["claim", "--job", ".a", "--holder", "h", "p"],
        &["claim", "--job", "a b", "--holder", "h", "p"],
        &["claim", "--job", "a/b", "--holder", "h", "p"],
        &["claim", "--job", "é", "--holder", "h", "p"],
        &["claim", "--job", "", "--holder", "h", "p"],
        &["claim", "--job", "-a", "--holder", "h", "p"],
        &[
            "claim", "--job", "c", "--holder", "h", "--parent", "a/b", "q",
        ],
        &[
            "claim", "--job", "c", "--holder", "h", "--parent", ".p", "q",
        ],
    ];
    for args in refused {
        let output = fixture.run(Program::Preview, args, "", NOW);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(
            stderr.starts_with("{\"event\":\"error\",\"reason\":\"usage\""),
            "{args:?}: {stderr}"
        );
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(fixture.root_oid(), root, "{args:?}");
        assert_eq!(fixture.objects(), objects, "{args:?}");
    }
    for input in [
        "job: .a\nholder: h\npaths:\np\n",
        "job: ok\nholder: h\nparent: a/b\npaths:\np\n",
    ] {
        let output = fixture.run(Program::Preview, &["batch"], input, NOW);
        assert_eq!(output.status.code(), Some(2), "{input}: {output:?}");
        assert_eq!(fixture.root_oid(), root, "{input}");
        assert_eq!(fixture.objects(), objects, "{input}");
    }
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

/// A reservation the preview claims is shown, extended and released by the
/// reference with its acquisition identity unchanged.
#[test]
fn the_reference_extends_and_releases_a_preview_reservation() {
    let fixture = Fixture::new();
    let claimed = fixture.run(
        Program::Preview,
        &[
            "claim", "--job", "j", "--holder", "h", "--note", "n", "a", "src/",
        ],
        "",
        NOW,
    );
    assert!(claimed.status.success(), "{claimed:?}");
    let line = String::from_utf8(claimed.stdout).expect("UTF-8");
    let acquisition = field(&line, "acquisition");
    let record = field(&line, "record");
    assert!(
        acquisition.starts_with(&format!("{NOW}-")),
        "an acquisition ID begins with the claim clock: {acquisition}"
    );
    let shown = fixture.reference(&["show", "--job", "j"], NOW);
    assert_eq!(field(&shown, "acquisition"), acquisition, "{shown}");
    assert_eq!(field(&shown, "record"), record, "{shown}");
    fixture.assert_healthy("claimed");

    let extended = fixture.reference(
        &[
            "extend",
            "--job",
            "j",
            "--ttl",
            "500",
            "--acquisition",
            &acquisition,
        ],
        NOW + 1,
    );
    assert_eq!(
        extended,
        format!(
            "{{\"event\":\"extended\",\"job\":\"j\",\"expires\":{}}}\n",
            NOW + 501
        )
    );
    let shown = fixture.reference(&["show", "--job", "j"], NOW + 1);
    assert_eq!(field(&shown, "acquisition"), acquisition, "{shown}");
    assert!(
        shown.contains(&format!("\"expires\":{}", NOW + 501)),
        "{shown}"
    );

    fixture.reference(
        &["release", "--job", "j", "--acquisition", &acquisition],
        NOW + 2,
    );
    assert_eq!(fixture.reference(&["list"], NOW + 2), "");
    fixture.assert_healthy("released");
}

/// Ten concurrent claims of one path: one wins, nine are refused with `live`
/// or `transaction`, and the root stays healthy.
#[test]
fn ten_concurrent_claims_of_one_path_have_one_winner() {
    let fixture = Arc::new(Fixture::new());
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "seed"], NOW);
    let start = Arc::new(Barrier::new(10));
    let workers: Vec<_> = (0..10)
        .map(|n| {
            let fixture = Arc::clone(&fixture);
            let start = Arc::clone(&start);
            std::thread::spawn(move || {
                let job = format!("job-{n}");
                start.wait();
                fixture.run(
                    Program::Preview,
                    &["claim", "--job", &job, "--holder", "h", "shared"],
                    "",
                    NOW,
                )
            })
        })
        .collect();
    let outputs: Vec<Output> = workers
        .into_iter()
        .map(|worker| worker.join().expect("a worker"))
        .collect();
    let winners = outputs
        .iter()
        .filter(|output| output.status.success())
        .count();
    assert_eq!(winners, 1, "{outputs:?}");
    for output in outputs.iter().filter(|output| !output.status.success()) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let live = stderr.starts_with("{\"event\":\"refused\",\"path\":\"shared\",");
        let transaction = stderr.starts_with("{\"event\":\"refused\",\"reason\":\"transaction\",");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(live || transaction, "{stderr}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
    fixture.assert_healthy("after the race");
}

/// With the object directory read-only, a claim is `store-write`, exit 2,
/// and publishes nothing.
#[test]
fn a_store_whose_objects_cannot_be_written_is_store_write() {
    let fixture = Fixture::new();
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "s"], NOW);
    let root = fixture.root_oid();
    let objects = fixture.store().join("objects");
    for directory in walk(&objects).into_iter().filter(|path| path.is_dir()) {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555)).expect("chmod");
    }
    let probe = objects.join("probe");
    if fs::write(&probe, b"").is_ok() {
        // A privileged user ignores directory permissions (the CI container
        // runs as root); test/store-failures.py covers the case there.
        eprintln!("permissions are not enforced for this user");
        let _ = fs::remove_file(&probe);
        return;
    }
    let output = fixture.run(
        Program::Preview,
        &["claim", "--job", "new", "--holder", "h", "new.md"],
        "",
        NOW,
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        stderr.starts_with("{\"event\":\"error\",\"reason\":\"store-write\""),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(fixture.root_oid(), root);
}
