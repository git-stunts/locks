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

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Barrier};

#[path = "support/preview_fixture.rs"]
mod preview_fixture;
use preview_fixture::{Fixture, Program, base_environment, walk};

/// The lease clock of every step unless a case sets another.
const NOW: u64 = 1_000_000;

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
    /// `program ARGS` in the subject with `input` on stdin at lease clock `now`.
    fn run(&self, program: Program, args: &[&str], input: &str, now: u64) -> Output {
        self.run_with(program, args, input, now, &[])
    }

    /// [`Self::run`] with `env` set on top of the case's environment.
    fn run_with(
        &self,
        program: Program,
        args: &[&str],
        input: &str,
        now: u64,
        env: &[(&str, &OsStr)],
    ) -> Output {
        let mut child = self
            .command(program)
            .env("GIT_LOCKS_NOW", now.to_string())
            .envs(env.iter().copied())
            .args(args)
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

    /// Read the exact blob the current authority names for this claim.
    fn claimed_record(&self, line: &str) -> String {
        let store = self.store();
        let args = ["--git-dir", store.to_str().expect("UTF-8 store")];
        let entry = format!("refs/locks/state:jobs/{}", field(line, "job"));
        let oid = git(&[args[0], args[1], "rev-parse", &entry], &self.root);
        assert!(oid.status.success(), "{entry}: {oid:?}");
        assert_eq!(
            String::from_utf8_lossy(&oid.stdout).trim_end(),
            field(line, "record"),
            "{line}"
        );
        let record = git(&[args[0], args[1], "cat-file", "blob", &entry], &self.root);
        assert!(record.status.success(), "{entry}: {record:?}");
        let text = String::from_utf8(record.stdout).expect("UTF-8 record");
        let acquisition = format!("\nacquisition: {}\n", field(line, "acquisition"));
        assert_eq!(text.matches(&acquisition).count(), 1, "{line}: {text:?}");
        text.replace(&acquisition, "\nacquisition: <opaque>\n")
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
            let expected = String::from_utf8(expected.stdout).expect("reference claim lines");
            let got = String::from_utf8(got.stdout).expect("preview claim lines");
            assert!(!expected.is_empty(), "{name}: no claim output");
            for (reference_line, preview_line) in expected.lines().zip(got.lines()) {
                assert_eq!(
                    preview.claimed_record(preview_line),
                    reference.claimed_record(reference_line),
                    "{name}: stored record differs"
                );
            }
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

#[test]
fn a_batch_reports_every_duplicate_overlap() {
    let input = "job: files\nholder: h\npaths:\nsrc/z.rs\nsrc/a.rs\nsrc/m.rs\n\njob: prefix\nholder: h\npaths:\nsrc/\n";
    let expected = [
        r#"{"event":"refused","reason":"duplicate","path":"src/","via":"src/a.rs"}"#,
        r#"{"event":"refused","reason":"duplicate","path":"src/","via":"src/m.rs"}"#,
        r#"{"event":"refused","reason":"duplicate","path":"src/","via":"src/z.rs"}"#,
    ];
    for program in [Program::Reference, Program::Preview] {
        let fixture = Fixture::new();
        fixture.reference(&["claim", "--job", "seed", "--holder", "h", "seed"], NOW);
        let before = fixture.root_oid().expect("seed claim published a root");
        let output = fixture.run(program, &["batch"], input, NOW);
        assert_eq!(output.status.code(), Some(1), "{program:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{program:?}: {output:?}");
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 refusals");
        let mut refusals: Vec<_> = stderr.lines().collect();
        refusals.sort_unstable();
        assert_eq!(refusals, expected, "{program:?}");
        assert_eq!(
            fixture.root_oid().as_deref(),
            Some(before.as_str()),
            "{program:?}"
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
        // An explicitly empty parent is refused, never read as no parent (#211).
        &["claim", "--job", "c", "--holder", "h", "--parent", "", "q"],
        &[
            "with", "--job", "w", "--holder", "h", "--parent", "", "q", "--", "true",
        ],
        &["claim", "--job", "c", "--holder", "h", "q", "--parent"],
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
        assert!(output.stdout.is_empty(), "{input}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.lines().count(), 1, "{input}: {stderr}");
        assert!(
            stderr.starts_with("{\"event\":\"error\",\"reason\":\"usage\","),
            "{input}: {stderr}"
        );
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
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
    fixture.assert_healthy("after the race");
}

#[test]
fn a_claim_that_loses_the_root_replans_without_publishing() {
    let fixture = Fixture::new();
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "seed"], NOW);
    let original = fixture.root_oid().expect("seed authority");
    let gate = fixture.root.join("commit");
    let ready = fixture.root.join("commit.ready");
    let trace = fixture.root.join("transaction");
    assert!(
        Command::new("mkfifo")
            .arg(&ready)
            .status()
            .expect("mkfifo")
            .success()
    );
    let shim = fixture.root.join("git");
    fs::write(
        &shim,
        r#"#!/bin/sh
case " $* " in
    *" update-ref "*" --stdin "*)
        tee -a "$CLAIM_TRANSACTION" | PATH="$CLAIM_REAL_PATH" git "$@"
        exit "$?" ;;
esac
PATH="$CLAIM_REAL_PATH" exec git "$@"
"#,
    )
    .expect("write Git shim");
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).expect("chmod Git shim");
    let real_path = std::env::var_os("PATH").expect("PATH");
    let path = std::env::join_paths(
        std::iter::once(fixture.root.clone()).chain(std::env::split_paths(&real_path)),
    )
    .expect("prepend Git shim");
    let losing = fixture
        .command(Program::Preview)
        .env("GIT_LOCKS_NOW", NOW.to_string())
        .env("GIT_LOCKS_PAUSE_BEFORE_COMMIT", &gate)
        .env("CLAIM_TRANSACTION", &trace)
        .env("CLAIM_REAL_PATH", real_path)
        .env("PATH", path)
        .args(["claim", "--job", "loser", "--holder", "h", "shared"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start gated claim");
    let announcement = fs::read_to_string(&ready).expect("read commit gate announcement");
    fs::remove_file(&ready).expect("allow later attempts to pass the gate");
    let won = fixture.run(
        Program::Reference,
        &["claim", "--job", "winner", "--holder", "h", "shared"],
        "",
        NOW,
    );
    let winner_root = fixture.root_oid();
    fs::write(&gate, b"").expect("release commit gate");
    let lost = losing.wait_with_output().expect("wait for losing claim");
    assert_eq!(announcement, "ready\n");
    assert!(won.status.success(), "{won:?}");
    let winner_root = winner_root.expect("winner authority");
    assert_ne!(winner_root, original);
    let attempted = fs::read_to_string(&trace).expect("the losing CAS reached Git");
    let lines: Vec<_> = attempted.lines().collect();
    assert_eq!(lines.len(), 4, "{attempted}");
    assert_eq!(lines[0], "start", "{attempted}");
    assert!(
        lines[1].starts_with("update refs/locks/state ") && lines[1].ends_with(&original),
        "{attempted}"
    );
    assert_eq!(&lines[2..], ["prepare", "commit"], "{attempted}");
    assert_eq!(lost.status.code(), Some(1), "{lost:?}");
    assert!(lost.stdout.is_empty(), "{lost:?}");
    let refusal = String::from_utf8(lost.stderr).expect("UTF-8 refusal");
    assert_eq!(refusal.lines().count(), 1, "{refusal}");
    assert!(
        refusal.starts_with("{\"event\":\"refused\",\"path\":\"shared\","),
        "{refusal}"
    );
    assert_eq!(field(&refusal, "job"), "winner", "{refusal}");
    assert_eq!(fixture.root_oid().as_deref(), Some(winner_root.as_str()));
    fixture.assert_healthy("after the forced root loss");
}

fn account_number(args: &[&str]) -> u32 {
    let output = Command::new("id").args(args).output().expect("run id");
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .expect("numeric account ID")
}

/// With the object directory read-only, a claim is `store-write`, exit 2,
/// and publishes nothing.
#[test]
fn a_store_whose_objects_cannot_be_written_is_store_write() {
    // Run the whole fixture as an unprivileged account in the hosted Rust
    // container so Git sees a repository owned by the invoking process.
    if account_number(&["-u"]) == 0 {
        let uid = account_number(&["-u", "nobody"]);
        let gid = account_number(&["-g", "nobody"]);
        assert_ne!(uid, 0);
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "a_store_whose_objects_cannot_be_written_is_store_write",
                "--nocapture",
            ])
            .uid(uid)
            .gid(gid)
            .output()
            .expect("run the read-only fixture as nobody");
        assert!(output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("verified read-only object directory"),
            "{output:?}"
        );
        return;
    }
    let fixture = Fixture::new();
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "s"], NOW);
    let root = fixture.root_oid();
    let objects = fixture.store().join("objects");
    for directory in walk(&objects).into_iter().filter(|path| path.is_dir()) {
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555)).expect("chmod");
    }
    assert_eq!(
        fs::write(objects.join("probe"), b"")
            .expect_err("object directory must refuse writes")
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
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
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(fixture.root_oid(), root);
    eprintln!("verified read-only object directory");
}

#[test]
fn claim_gate_runs_the_sleep_shim() {
    for program in [Program::Reference, Program::Preview] {
        let fixture = Fixture::new();
        let shim = fixture.root.join("shim");
        fs::create_dir(&shim).expect("create the shim directory");
        let sleep = shim.join("sleep");
        fs::write(
            &sleep,
            b"#!/bin/sh\nprintf '%s\\n' \"$1\" >\"$GIT_LOCKS_PAUSE_BEFORE_COMMIT\"\n",
        )
        .expect("write the sleep shim");
        fs::set_permissions(&sleep, fs::Permissions::from_mode(0o755))
            .expect("chmod the sleep shim");
        let gate = fixture.root.join("commit-gate");
        let mut path = shim.into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").expect("PATH"));
        let output = fixture.run_with(
            program,
            &["claim", "--job", "job", "--holder", "holder", "path.md"],
            "",
            NOW,
            &[
                ("PATH", &path),
                ("GIT_LOCKS_PAUSE_BEFORE_COMMIT", gate.as_os_str()),
            ],
        );
        assert!(output.status.success(), "{program:?}: {output:?}");
        assert_eq!(
            fs::read_to_string(&gate).unwrap_or_default(),
            "0.05\n",
            "{program:?} did not pause through the sleep shim"
        );
    }
}

/// The Git processes `program ARGS` starts in `fixture`, counted by a `git`
/// shim first on `PATH`, as `git_count` in `test/test.sh` counts them. The
/// command must succeed.
fn git_processes(fixture: &Fixture, program: Program, args: &[&str]) -> Vec<u8> {
    let shim = fixture.root.join("shim");
    let count = fixture.root.join("count");
    if !shim.exists() {
        let real = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
            .map(|directory| directory.join("git"))
            .find(|candidate| candidate.is_file())
            .expect("git is on PATH");
        fs::create_dir(&shim).expect("create the shim directory");
        let script = format!(
            "#!/bin/sh\ncase \" $* \" in\n  *' hash-object -w '*) printf w ;;\n  *' hash-object --stdin '*|*' hash-object --no-filters --stdin '*) printf h ;;\n  *) printf 1 ;;\nesac >> '{}'\nexec '{}' \"$@\"\n",
            count.display(),
            real.display()
        );
        fs::write(shim.join("git"), script).expect("write the git shim");
        fs::set_permissions(shim.join("git"), fs::Permissions::from_mode(0o755))
            .expect("chmod the git shim");
    }
    let _ = fs::remove_file(&count);
    let mut path = shim.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH"));
    let output = fixture.run_with(program, args, "", NOW, &[("PATH", &path)]);
    assert!(output.status.success(), "{program:?} {args:?}: {output:?}");
    // Every claim starts Git, so a missing count means the shim never ran.
    let started = fs::read(&count).expect("the git shim counted the claim's processes");
    assert!(!started.is_empty(), "{program:?} {args:?}: no Git process");
    started
}

/// A 3-path claim on a store of fifty reservations starts no more Git
/// processes than the reference's claim of the same shape on the same store,
/// and at most the seventeen `test/test.sh` allows. Its path keys all use the
/// existing batch, and Git hashes the record once as it writes the object.
#[test]
fn a_claim_fits_the_git_process_budget() {
    for format in ["sha1", "sha256"] {
        assert_claim_fits_the_git_process_budget(format);
    }
}

fn assert_claim_fits_the_git_process_budget(format: &str) {
    const BUDGET: usize = 17;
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
    );
    assert!(init.status.success(), "{format}: {init:?}");
    for n in 1..=50 {
        let job = format!("j{n}");
        let path = format!("p{n}.md");
        fixture.reference(&["claim", "--job", &job, "--holder", "h", &path], NOW);
    }
    for (number, shape) in [
        ["aX.md", "bX.md", "cX.md"],
        ["srcX/a.rs", "srcX/b.rs", "docsX/"],
    ]
    .iter()
    .enumerate()
    {
        let mut counts = Vec::new();
        for (program, tag) in [(Program::Reference, "r"), (Program::Preview, "p")] {
            let job = format!("{tag}{number}");
            let paths: Vec<String> = shape.iter().map(|path| path.replace('X', tag)).collect();
            let mut args = vec!["claim", "--job", &job, "--holder", "h"];
            args.extend(paths.iter().map(String::as_str));
            counts.push(git_processes(&fixture, program, &args));
        }
        let (reference, preview) = (counts[0].len(), counts[1].len());
        assert!(
            preview <= reference && preview <= BUDGET,
            "{format} {shape:?}: the preview starts {preview} Git processes, the reference {reference}, the budget is {BUDGET}"
        );
        assert!(
            !counts[1].contains(&b'h'),
            "{format} {shape:?}: a separate record hash"
        );
        let mut writes = counts[1].iter().filter(|&&call| call == b'w');
        assert!(
            writes.next().is_some() && writes.next().is_none(),
            "{format} {shape:?}: expected one record write"
        );
    }
    fixture.assert_healthy("after the counted claims");
}

/// A `TMPDIR` whose name holds a newline still hashes the stored and the
/// requested paths: the batch names its inputs relative to its private
/// directory, as `hash_paths` (`lib/035-path-hashes.sh`) does
/// (git-stunts/locks#235).
#[test]
fn a_tmpdir_with_a_newline_still_hashes_paths() {
    let fixture = Fixture::new();
    fixture.reference(&["claim", "--job", "seed", "--holder", "h", "s.md"], NOW);
    let temp = fixture.root.join("tmp\nwith a newline");
    fs::create_dir(&temp).expect("create the temporary directory");
    let output = fixture.run_with(
        Program::Preview,
        &["claim", "--job", "new", "--holder", "h", "src/a.md", "b.md"],
        "",
        NOW,
        &[("TMPDIR", temp.as_os_str())],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(
        masked(&output.stdout),
        "{\"event\":\"claimed\",\"job\":\"new\",\"holder\":\"h\",\"claimed\":1000000,\"expires\":1014400,\"paths\":[\"b.md\",\"src/a.md\"],\"record\":\"*\",\"acquisition\":\"*\"}\n"
    );
    assert_eq!(
        fs::read_dir(&temp).expect("list TMPDIR").count(),
        0,
        "the private directories are removed"
    );
    fixture.assert_healthy("after a claim under a TMPDIR with a newline");
}

/// An operand that normalizes to nothing is refused with the reference's
/// words, `an empty path`, on `claim` and `check` alike.
#[test]
fn an_empty_path_is_refused_as_the_reference_refuses_it() {
    let fixture = Fixture::new();
    for args in [
        &["claim", "--job", "e", "--holder", "h", ""][..],
        &["claim", "--job", "e", "--holder", "h", "."],
        &["claim", "--job", "e", "--holder", "h", ".//./"],
        &["check", ""],
    ] {
        let expected = fixture.run(Program::Reference, args, "", NOW);
        let got = fixture.run(Program::Preview, args, "", NOW);
        assert_eq!(got.status.code(), Some(2), "{args:?}: {got:?}");
        assert_eq!(got.status.code(), expected.status.code(), "{args:?}");
        assert_eq!(got.stdout, expected.stdout, "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&got.stderr),
            "{\"event\":\"error\",\"reason\":\"usage\",\"detail\":\"an empty path\"}\n",
            "{args:?}"
        );
        assert_eq!(got.stderr, expected.stderr, "{args:?}");
    }
}

/// On a store with no root, a claim under a `TMPDIR` that does not
/// exist fails as the reference fails: nothing needs a path batch, so the
/// first private directory is the successor index, and the error is
/// `store-write`, exit 2, with nothing published.
#[test]
fn a_missing_tmpdir_on_a_store_without_paths_is_store_write() {
    let fixture = Fixture::new();
    let missing = fixture.root.join("no-such-tmp");
    let args = ["claim", "--job", "new", "--holder", "h", "src/a.md", "b.md"];
    let env: [(&str, &OsStr); 1] = [("TMPDIR", missing.as_os_str())];
    let expected = fixture.run_with(Program::Reference, &args, "", NOW, &env);
    let got = fixture.run_with(Program::Preview, &args, "", NOW, &env);
    let prefix = "{\"event\":\"error\",\"reason\":\"store-write\",";
    for (who, output) in [("reference", &expected), ("preview", &got)] {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{who}: {output:?}");
        assert!(output.stdout.is_empty(), "{who}: {output:?}");
        assert!(stderr.starts_with(prefix), "{who}: {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{who}: {stderr}");
    }
    assert_eq!(fixture.root_oid(), None, "nothing published");
}

#[test]
fn a_refused_claim_or_batch_leaves_its_authority_intact() {
    let claim = at(&["claim", "--job", "blocked", "--holder", "bob", "held.md"]);
    let batch = batch(
        "job: free\nholder: bob\npaths:\nfree.md\n\njob: blocked\nholder: bob\npaths:\nheld.md\n",
    );
    for step in [claim, batch] {
        for program in [Program::Reference, Program::Preview] {
            let fixture = Fixture::new();
            fixture.reference(
                &[
                    "claim", "--job", "owner", "--holder", "alice", "--ttl", "60", "held.md",
                ],
                NOW,
            );
            let store = fixture.store();
            let store = store.to_str().expect("UTF-8 store");
            let inventory = |args: &[&str]| -> BTreeSet<String> {
                let mut full = vec!["--git-dir", store];
                full.extend_from_slice(args);
                let output = git(&full, &fixture.root);
                assert!(output.status.success(), "{full:?}: {output:?}");
                String::from_utf8(output.stdout)
                    .expect("UTF-8 object inventory")
                    .lines()
                    .map(str::to_owned)
                    .collect()
            };
            let objects = [
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ];
            let refs = ["for-each-ref", "--format=%(objectname) %(refname)"];
            let root = fixture.root_oid().expect("seed claim published a root");
            let before = inventory(&objects);
            let before_refs = inventory(&refs);

            let result = fixture.run(program, step.args, step.input, step.now);
            let case = (program, step.args[0]);
            assert_eq!(result.status.code(), Some(1), "{case:?}: {result:?}");
            assert!(result.stdout.is_empty(), "{case:?}: {result:?}");
            assert_eq!(
                String::from_utf8(result.stderr).expect("UTF-8 refusal"),
                format!(
                    "{{\"event\":\"refused\",\"path\":\"held.md\",\"holder\":\"alice\",\"job\":\"owner\",\"expires\":{}}}\n",
                    NOW + 60
                ),
                "{case:?}"
            );
            assert_eq!(
                fixture.root_oid().as_deref(),
                Some(root.as_str()),
                "{case:?}"
            );
            assert_eq!(inventory(&refs), before_refs, "{case:?} changed refs");
            let after = inventory(&objects);
            match program {
                Program::Preview => assert_eq!(after, before, "{case:?} wrote an object"),
                Program::Reference => {
                    assert!(before.is_subset(&after), "{case:?} removed an object");
                    let unreachable = inventory(&["fsck", "--unreachable", "--no-progress"]);
                    for oid in after.difference(&before) {
                        assert!(
                            unreachable.contains(&format!("unreachable blob {oid}")),
                            "{case:?} added an object other than an unreachable blob: {oid}"
                        );
                    }
                }
            }
        }
    }
}
