//! `git-locks-preview sem` beside the Bash reference (git-stunts/locks#149).
//! Each case builds the same store twice through `bin/git-locks`, runs the
//! step with the reference on one and the preview on the other, and requires
//! the same exit status and lines, with record and acquisition IDs masked;
//! the reference must then read the preview's store as healthy and list its
//! semaphores as it lists its own. The semaphore name catalogue, slots
//! released across implementations under guards, a TTL window at fixed
//! clocks, ten mixed concurrent acquirers, damaged stores and a `--wait` on
//! the test clock (git-stunts/locks#14) complete it. Every clock is
//! `GIT_LOCKS_NOW` or the `GIT_LOCKS_CLOCK` file; no test sleeps or measures
//! time.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Barrier};

#[path = "support/preview_fixture.rs"]
mod preview_fixture;
use preview_fixture::{Fixture, Program, base_environment, walk};

/// The lease clock of every step unless a case sets another.
const NOW: u64 = 1_000_000;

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
    /// `program ARGS` in the subject at lease clock `now`.
    fn run(&self, program: Program, args: &[&str], now: u64) -> Output {
        self.command(program)
            .env("GIT_LOCKS_NOW", now.to_string())
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("run a CLI")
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

    /// Publish a successor root with `entry` holding `bytes`, or removed.
    fn replace_entry(&self, entry: &str, bytes: Option<&[u8]>) {
        let index = self.root.join("fixture-index");
        let _ = fs::remove_file(&index);
        self.store_git(&["read-tree", "refs/locks/state"], Some(&index), None);
        // Mode 0 removes the entry; `--index-info` needs no work tree.
        let line = match bytes {
            Some(bytes) => {
                let oid = self.store_git(&["hash-object", "-w", "--stdin"], None, Some(bytes));
                format!("100644 {oid}\t{entry}\n")
            }
            None => format!("0 {}\t{entry}\n", "0".repeat(40)),
        };
        self.store_git(
            &["update-index", "--index-info"],
            Some(&index),
            Some(line.as_bytes()),
        );
        let tree = self.store_git(&["write-tree"], Some(&index), None);
        self.store_git(&["update-ref", "refs/locks/state", &tree], None, None);
        let _ = fs::remove_file(&index);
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

const CREATE: Step = at(&["sem", "create", "gpu", "--capacity", "2"]);
const ACQUIRE_A: Step = at(&["sem", "acquire", "gpu", "--job", "a", "--holder", "ha"]);
const ACQUIRE_B: Step = at(&["sem", "acquire", "gpu", "--job", "b", "--holder", "hb"]);
const SHORT_A: Step = at(&[
    "sem", "acquire", "gpu", "--job", "a", "--holder", "ha", "--ttl", "10",
]);

const CASES: &[Case] = &[
    Case {
        name: "create",
        setup: &[],
        step: CREATE,
        exit: 0,
        publishes: true,
    },
    Case {
        name: "create a zero-padded capacity",
        setup: &[],
        step: at(&["sem", "create", "gpu", "--capacity", "010"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "create the largest capacity",
        setup: &[],
        step: at(&["sem", "create", "gpu", "--capacity", "9223372036854775807"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "create an existing name",
        setup: &[CREATE],
        step: at(&["sem", "create", "gpu", "--capacity", "5"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "acquire a missing semaphore",
        setup: &[],
        step: ACQUIRE_A,
        exit: 1,
        publishes: false,
    },
    Case {
        name: "acquire a free slot",
        setup: &[CREATE],
        step: at(&[
            "sem", "acquire", "gpu", "--job", "a", "--holder", "h é", "--ttl", "060",
        ]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "acquire past capacity",
        setup: &[CREATE, ACQUIRE_A, ACQUIRE_B],
        step: at(&["sem", "acquire", "gpu", "--job", "c", "--holder", "hc"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "acquire past capacity with zero wait",
        setup: &[CREATE, ACQUIRE_A, ACQUIRE_B],
        step: at(&[
            "sem", "acquire", "gpu", "--job", "c", "--holder", "hc", "--wait", "0",
        ]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "a refresh by the same job at full capacity",
        setup: &[CREATE, ACQUIRE_A, ACQUIRE_B],
        step: later(
            &[
                "sem", "acquire", "gpu", "--job", "a", "--holder", "ha", "--ttl", "500",
            ],
            7,
        ),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "an acquisition evicts a slot expiring at its clock",
        setup: &[CREATE, SHORT_A, ACQUIRE_B],
        step: later(
            &["sem", "acquire", "gpu", "--job", "c", "--holder", "hc"],
            10,
        ),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "a slot one second before its expiry still counts",
        setup: &[CREATE, SHORT_A, ACQUIRE_B],
        step: later(
            &["sem", "acquire", "gpu", "--job", "c", "--holder", "hc"],
            9,
        ),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "a job re-acquires its own expired slot",
        setup: &[CREATE, SHORT_A],
        step: later(
            &["sem", "acquire", "gpu", "--job", "a", "--holder", "ha"],
            20,
        ),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release a slot",
        setup: &[CREATE, ACQUIRE_A, ACQUIRE_B],
        step: at(&["sem", "release", "gpu", "--job", "a"]),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release an expired slot, evicting the others",
        setup: &[CREATE, SHORT_A, ACQUIRE_B],
        step: later(&["sem", "release", "gpu", "--job", "b"], 30),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "release with no slot",
        setup: &[CREATE, ACQUIRE_A],
        step: at(&["sem", "release", "gpu", "--job", "zzz"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "release under a stale acquisition guard",
        setup: &[CREATE, ACQUIRE_A],
        step: at(&[
            "sem",
            "release",
            "gpu",
            "--job",
            "a",
            "--acquisition",
            "stale-owner",
        ]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "release under a stale record guard",
        setup: &[CREATE, ACQUIRE_A],
        step: at(&[
            "sem",
            "release",
            "gpu",
            "--job",
            "a",
            "--record",
            "0123456789abcdef0123456789abcdef01234567",
        ]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "release from a missing semaphore",
        setup: &[],
        step: at(&["sem", "release", "gpu", "--job", "a"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "show live slots with their remaining time",
        setup: &[CREATE, SHORT_A, ACQUIRE_B],
        step: later(&["sem", "show", "gpu"], 4),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "show omits a slot expiring at its clock",
        setup: &[CREATE, SHORT_A, ACQUIRE_B],
        step: later(&["sem", "show", "gpu"], 10),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "show a missing semaphore",
        setup: &[],
        step: at(&["sem", "show", "gpu"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "list every semaphore in entry order",
        setup: &[
            CREATE,
            at(&["sem", "create", "meta", "--capacity", "1"]),
            at(&["sem", "create", "a", "--capacity", "3"]),
            at(&["sem", "acquire", "a", "--job", "meta", "--holder", "h"]),
            ACQUIRE_B,
        ],
        step: at(&["sem", "list"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "list an empty store",
        setup: &[],
        step: at(&["sem", "list"]),
        exit: 0,
        publishes: false,
    },
    Case {
        name: "delete with a live slot",
        setup: &[CREATE, ACQUIRE_A],
        step: at(&["sem", "delete", "gpu"]),
        exit: 1,
        publishes: false,
    },
    Case {
        name: "delete with only expired slots",
        setup: &[CREATE, SHORT_A],
        step: later(&["sem", "delete", "gpu"], 10),
        exit: 0,
        publishes: true,
    },
    Case {
        name: "delete a missing semaphore",
        setup: &[],
        step: at(&["sem", "delete", "gpu"]),
        exit: 1,
        publishes: false,
    },
];

#[test]
fn semaphore_commands_match_the_reference() {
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
        assert_eq!(
            masked(
                preview
                    .reference(&["sem", "list"], case.step.now)
                    .as_bytes()
            ),
            masked(
                reference
                    .reference(&["sem", "list"], case.step.now)
                    .as_bytes()
            ),
            "{name}: sem list"
        );
    }
}

/// `--capacity 010` is stored and printed as 10; the largest capacity is
/// accepted; one past it and zero are usage errors that leave the root and
/// the object directory unchanged.
#[test]
fn capacities_are_canonical_decimals_within_range() {
    let fixture = Fixture::new();
    let created = fixture.ok(
        Program::Preview,
        &["sem", "create", "ten", "--capacity", "010"],
        NOW,
    );
    assert_eq!(
        created,
        "{\"event\":\"created\",\"semaphore\":\"ten\",\"capacity\":10}\n"
    );
    let meta = fixture.store_git(
        &["cat-file", "-p", "refs/locks/state:sem/ten/meta"],
        None,
        None,
    );
    assert!(meta.lines().any(|line| line == "capacity: 10"), "{meta}");
    assert!(
        fixture
            .ok(Program::Preview, &["sem", "show", "ten"], NOW)
            .starts_with("{\"semaphore\":\"ten\",\"capacity\":10,")
    );
    let largest = fixture.ok(
        Program::Preview,
        &["sem", "create", "max", "--capacity", "9223372036854775807"],
        NOW,
    );
    assert!(
        largest.contains("\"capacity\":9223372036854775807}"),
        "{largest}"
    );
    let root = fixture.root_oid();
    let object_directory = fixture.store().join("objects");
    let objects = walk(&object_directory);
    for capacity in ["9223372036854775808", "0"] {
        let output = fixture.run(
            Program::Preview,
            &["sem", "create", "over", "--capacity", capacity],
            NOW,
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{capacity}: {output:?}");
        assert!(
            stderr.starts_with("{\"event\":\"error\",\"reason\":\"usage\""),
            "{capacity}: {stderr}"
        );
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(output.stdout.is_empty());
        assert_eq!(fixture.root_oid(), root, "{capacity}");
        assert_eq!(walk(&object_directory), objects, "{capacity}");
    }
}

/// For every semaphore name of the key grammar catalogue, `sem create` and
/// `sem show` agree: an accepted name is shown after its creation, and a
/// refused one is a usage error from both with no write.
#[test]
fn create_and_show_agree_on_every_catalogue_name() {
    let fixture = Fixture::new();
    let long_name = "x".repeat(256);
    for name in [
        "a.lock", "a..b", "a.", "a-b_c.d", "Build", "build", "0", "meta", "slots", &long_name,
    ] {
        let created = fixture.ok(
            Program::Preview,
            &["sem", "create", name, "--capacity", "1"],
            NOW,
        );
        assert!(
            created.starts_with("{\"event\":\"created\""),
            "{name}: {created}"
        );
        for program in [Program::Preview, Program::Reference] {
            let shown = fixture.ok(program, &["sem", "show", name], NOW);
            assert_eq!(
                shown,
                format!("{{\"semaphore\":\"{name}\",\"capacity\":1,\"live\":0,\"slots\":[]}}\n"),
                "{program:?} {name}"
            );
        }
    }
    let root = fixture.root_oid();
    let objects = fixture.store_git(&["count-objects", "-v"], None, None);
    for name in [".a", "a b", "a/b", "é", "", "-a", "a\nb", "a:b", "a*b"] {
        for args in [
            vec!["sem", "create", name, "--capacity", "1"],
            vec!["sem", "show", name],
        ] {
            let output = fixture.run(Program::Preview, &args, NOW);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
            assert!(
                stderr.starts_with("{\"event\":\"error\",\"reason\":\"usage\""),
                "{args:?}: {stderr}"
            );
            assert!(output.stdout.is_empty(), "{args:?}");
            assert_eq!(fixture.root_oid(), root, "{args:?}");
        }
    }
    assert_eq!(
        fixture.store_git(&["count-objects", "-v"], None, None),
        objects
    );
    fixture.assert_healthy("catalogue");
}

#[test]
fn semaphore_commands_on_an_existing_store_with_a_missing_tmpdir() {
    let fixture = Fixture::new();
    let missing = "missing-tmpdir";
    let missing_path = fixture.subject().join(missing);
    let run = |program, args: &[&str]| {
        fixture
            .command(program)
            .env("GIT_LOCKS_NOW", NOW.to_string())
            .env("TMPDIR", missing)
            .args(args)
            .output()
            .expect("run a semaphore command")
    };
    fixture.reference(&["sem", "list"], NOW);
    for program in [Program::Reference, Program::Preview] {
        let output = run(program, &["sem", "list"]);
        assert!(output.status.success(), "{program:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{program:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{program:?}: {output:?}");
        assert_eq!(fixture.root_oid(), None, "{program:?}");
    }

    fixture.reference(CREATE.args, NOW);
    let root = fixture.root_oid();
    let objects = fixture.store_git(&["count-objects", "-v"], None, None);
    // Bash and Rust use different native operations to detect the missing directory.
    // Use the current platform's error text so the test can pin the complete line.
    let mktemp = Command::new("mktemp")
        .env_clear()
        .envs(base_environment())
        .current_dir(fixture.subject())
        .arg(format!("{missing}/git-locks-read.XXXXXXXX"))
        .output()
        .expect("run mktemp on the missing directory");
    assert!(!mktemp.status.success(), "{mktemp:?}");
    assert!(mktemp.stdout.is_empty(), "{mktemp:?}");
    let mktemp_error = std::str::from_utf8(&mktemp.stderr)
        .expect("mktemp stderr in the C locale")
        .trim_end_matches('\n');
    let metadata_error = fs::metadata(&missing_path).expect_err("directory is missing");
    assert_eq!(metadata_error.kind(), std::io::ErrorKind::NotFound);
    let expected = [
        (
            Program::Reference,
            format!("cat-file --batch exited 2: cannot prepare text capture: {mktemp_error}"),
        ),
        (
            Program::Preview,
            format!(
                "operational failure: cannot prepare record capture in TMPDIR: {metadata_error}"
            ),
        ),
    ]
    .map(|(program, detail)| {
        // Debug string quoting agrees with JSON for printable ASCII.
        assert!(
            detail
                .bytes()
                .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
        );
        let line =
            format!("{{\"event\":\"error\",\"reason\":\"store-read\",\"detail\":{detail:?}}}\n");
        (program, line)
    });
    let commands: &[&[&str]] = &[
        &["sem", "show", "gpu"],
        &["sem", "list"],
        &["sem", "create", "other", "--capacity", "1"],
        ACQUIRE_A.args,
        &["sem", "release", "gpu", "--job", "a"],
        &["sem", "delete", "gpu"],
    ];
    for &args in commands {
        for (program, line) in &expected {
            let output = run(*program, args);
            assert_eq!(
                output.status.code(),
                Some(2),
                "{program:?} {args:?}: {output:?}"
            );
            assert!(output.stdout.is_empty(), "{program:?} {args:?}: {output:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                line.as_str(),
                "{program:?} {args:?}"
            );
            assert_eq!(fixture.root_oid(), root, "{program:?} {args:?}");
            assert_eq!(
                fixture.store_git(&["count-objects", "-v"], None, None),
                objects,
                "{program:?} {args:?}"
            );
        }
    }
    assert!(!missing_path.exists());
}

/// A slot acquired by either implementation is released by the other under
/// its acquisition guard; a mismatched guard is `superseded` in both and
/// leaves the slot in place.
#[test]
fn slots_cross_implementations_under_guards() {
    for (acquirer, releaser) in [
        (Program::Preview, Program::Reference),
        (Program::Reference, Program::Preview),
    ] {
        let fixture = Fixture::new();
        fixture.reference(&["sem", "create", "gpu", "--capacity", "1"], NOW);
        let line = fixture.ok(
            acquirer,
            &["sem", "acquire", "gpu", "--job", "j", "--holder", "h"],
            NOW,
        );
        let acquisition = field(&line, "acquisition");
        let record = field(&line, "record");
        let shown = fixture.ok(releaser, &["sem", "show", "gpu"], NOW);
        assert_eq!(field(&shown, "acquisition"), acquisition, "{shown}");
        assert_eq!(field(&shown, "record"), record, "{shown}");
        for program in [Program::Preview, Program::Reference] {
            let refused = fixture.ok(
                program,
                &[
                    "sem",
                    "release",
                    "gpu",
                    "--job",
                    "j",
                    "--acquisition",
                    "someone-else",
                    "--record",
                    &record,
                ],
                NOW,
            );
            assert_eq!(
                refused,
                "{\"event\":\"nothing\",\"semaphore\":\"gpu\",\"job\":\"j\",\"reason\":\"superseded\"}\n",
                "{program:?}"
            );
        }
        let released = fixture.ok(
            releaser,
            &[
                "sem",
                "release",
                "gpu",
                "--job",
                "j",
                "--acquisition",
                &acquisition,
                "--record",
                &record,
            ],
            NOW + 1,
        );
        assert_eq!(
            released,
            "{\"event\":\"released\",\"semaphore\":\"gpu\",\"job\":\"j\",\"live\":0,\"capacity\":1}\n",
            "{acquirer:?} then {releaser:?}"
        );
        assert_eq!(
            fixture.entries(),
            ["sem/gpu/gen", "sem/gpu/meta"],
            "{acquirer:?} then {releaser:?}"
        );
        fixture.assert_healthy("released across implementations");
    }
}

/// At fixed clocks, slots acquired with `--ttl W` on a capacity-3 semaphore
/// admit three acquirers, refuse a fourth inside the window, and admit a
/// fifth at its end, evicting the expired slots in the same publication
/// (the 0.7.0 behavior of git-stunts/locks#77).
#[test]
fn a_ttl_window_admits_again_once_it_ends() {
    const W: u64 = 60;
    let fixture = Fixture::new();
    fixture.ok(
        Program::Preview,
        &["sem", "create", "rate", "--capacity", "3"],
        NOW,
    );
    for (n, job) in ["r1", "r2", "r3"].into_iter().enumerate() {
        let line = fixture.ok(
            Program::Preview,
            &[
                "sem", "acquire", "rate", "--job", job, "--holder", "h", "--ttl", "60",
            ],
            NOW + n as u64,
        );
        assert!(line.contains(&format!("\"live\":{}", n + 1)), "{line}");
    }
    let refused = fixture.run(
        Program::Preview,
        &[
            "sem", "acquire", "rate", "--job", "r4", "--holder", "h", "--ttl", "60",
        ],
        NOW + W - 1,
    );
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert_eq!(
        String::from_utf8_lossy(&refused.stderr),
        "{\"event\":\"refused\",\"reason\":\"capacity\",\"semaphore\":\"rate\",\"capacity\":3,\"live\":3}\n"
    );
    // r1 expires at NOW + W; r2 and r3 a second and two later.
    let admitted = fixture.ok(
        Program::Preview,
        &[
            "sem", "acquire", "rate", "--job", "r5", "--holder", "h", "--ttl", "60",
        ],
        NOW + W + 2,
    );
    assert!(admitted.contains("\"live\":1,\"capacity\":3"), "{admitted}");
    assert_eq!(
        fixture.entries(),
        ["sem/rate/gen", "sem/rate/meta", "sem/rate/slots/r5"],
        "the expired slots left in the same publication"
    );
    fixture.assert_healthy("after the window");
}

/// Ten concurrent acquirers of a capacity-2 semaphore, preview and reference
/// processes mixed, leave exactly two live slots; the other eight exit 1
/// with `capacity`. Each round shifts which acquirers run the reference.
#[test]
fn ten_mixed_acquirers_of_capacity_two_leave_two_slots() {
    for round in 0..3_usize {
        let fixture = Arc::new(Fixture::new());
        fixture.reference(&["sem", "create", "pool", "--capacity", "2"], NOW);
        let start = Arc::new(Barrier::new(10));
        let workers: Vec<_> = (0..10_usize)
            .map(|n| {
                let fixture = Arc::clone(&fixture);
                let start = Arc::clone(&start);
                let program = if (n + round) % 2 == 0 {
                    Program::Preview
                } else {
                    Program::Reference
                };
                std::thread::spawn(move || {
                    let job = format!("job-{n}");
                    start.wait();
                    let output = fixture.run(
                        program,
                        &["sem", "acquire", "pool", "--job", &job, "--holder", "h"],
                        NOW,
                    );
                    (program, output)
                })
            })
            .collect();
        let outputs: Vec<(Program, Output)> = workers
            .into_iter()
            .map(|worker| worker.join().expect("a worker"))
            .collect();
        let winners = outputs
            .iter()
            .filter(|(_, output)| output.status.success())
            .count();
        assert_eq!(winners, 2, "round {round}: {outputs:?}");
        for (program, output) in outputs
            .iter()
            .filter(|(_, output)| !output.status.success())
        {
            assert_eq!(output.status.code(), Some(1), "{program:?}: {output:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).starts_with(
                    "{\"event\":\"refused\",\"reason\":\"capacity\",\"semaphore\":\"pool\",\"capacity\":2,\"live\":2}"
                ),
                "{program:?}: {output:?}"
            );
            assert!(output.stdout.is_empty(), "{program:?}: {output:?}");
        }
        let shown = fixture.ok(Program::Preview, &["sem", "show", "pool"], NOW);
        assert!(
            shown.starts_with("{\"semaphore\":\"pool\",\"capacity\":2,\"live\":2,"),
            "{shown}"
        );
        let slots = fixture
            .entries()
            .into_iter()
            .filter(|entry| entry.starts_with("sem/pool/slots/"))
            .count();
        assert_eq!(slots, 2, "round {round}");
        fixture.assert_healthy("after the race");
    }
}

/// A malformed slot record and a semaphore whose metadata is missing while
/// slots remain are `store-read`, exit 2, for every verb, and change nothing.
#[test]
fn damaged_semaphores_are_store_read() {
    let malformed = Fixture::new();
    malformed.reference(&["sem", "create", "gpu", "--capacity", "2"], NOW);
    malformed.reference(
        &["sem", "acquire", "gpu", "--job", "a", "--holder", "h"],
        NOW,
    );
    malformed.replace_entry(
        "sem/gpu/slots/a",
        Some(b"schema: git-locks-slot/1\nsemaphore: gpu\njob: a\n"),
    );
    let orphan = Fixture::new();
    orphan.reference(&["sem", "create", "gpu", "--capacity", "2"], NOW);
    orphan.reference(
        &["sem", "acquire", "gpu", "--job", "a", "--holder", "h"],
        NOW,
    );
    orphan.replace_entry("sem/gpu/meta", None);
    for fixture in [&malformed, &orphan] {
        let root = fixture.root_oid();
        let objects = fixture.store_git(&["count-objects", "-v"], None, None);
        for args in [
            &["sem", "show", "gpu"][..],
            &["sem", "list"],
            &["sem", "acquire", "gpu", "--job", "b", "--holder", "h"],
            &["sem", "release", "gpu", "--job", "a"],
            &["sem", "delete", "gpu"],
            &["sem", "create", "other", "--capacity", "1"],
            &["claim", "--job", "b", "--holder", "h", "held.md"],
        ] {
            let check = |program| {
                let output = fixture.run(program, args, NOW);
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
                assert_eq!(
                    fixture.store_git(&["count-objects", "-v"], None, None),
                    objects,
                    "{program:?} {args:?}"
                );
                output
            };
            let reference = check(Program::Reference);
            let preview = check(Program::Preview);
            assert_eq!(
                String::from_utf8_lossy(&preview.stderr),
                String::from_utf8_lossy(&reference.stderr),
                "{args:?}"
            );
        }
    }
}

#[test]
fn create_refuses_a_root_with_only_its_generation() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "2"], NOW);
    fixture.replace_entry("sem/gpu/meta", None);
    assert_eq!(fixture.entries(), ["sem/gpu/gen"]);

    let refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
    let objects = [
        "cat-file",
        "--batch-all-objects",
        "--batch-check=%(objectname)",
    ];
    let before_refs = fixture.store_git(&refs, None, None);
    let before_objects = fixture.store_git(&objects, None, None);

    for program in [Program::Reference, Program::Preview] {
        let output = fixture.run(program, &["sem", "create", "gpu", "--capacity", "1"], NOW);
        assert_eq!(output.status.code(), Some(2), "{program:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{program:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.lines().count() == 1
                && stderr.starts_with(r#"{"event":"error","reason":"store-read","detail":"#),
            "{program:?}: {stderr}"
        );
        assert_eq!(
            fixture.store_git(&refs, None, None),
            before_refs,
            "{program:?}"
        );
        assert_eq!(
            fixture.store_git(&objects, None, None),
            before_objects,
            "{program:?}"
        );
    }
}

/// What a waiting preview did next: wrote a line to its clock's readiness
/// FIFO, or exited.
enum Next {
    Ready(String),
    Exit(Output),
}

/// `sem acquire --wait` (git-stunts/locks#14): a free slot is acquired at
/// once; on a full semaphore the waiter announces the next second of its
/// test clock on `<clock>.ready`, and once the clock passes its deadline it
/// refuses with the capacity it last observed, exit 1, leaving the root
/// unchanged. Synchronized on the FIFO and process exit only.
#[test]
fn sem_acquire_waits_on_the_test_clock_until_its_deadline() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"], NOW);
    let acquired = fixture.ok(
        Program::Preview,
        &[
            "sem", "acquire", "gpu", "--job", "a", "--holder", "h", "--wait", "5",
        ],
        NOW,
    );
    assert!(
        acquired.starts_with("{\"event\":\"acquired\",\"semaphore\":\"gpu\",\"job\":\"a\""),
        "{acquired}"
    );
    let root = fixture.root_oid();
    let waiter = Waiter::start(&fixture, 1000, "b", "5");
    waiter.paused_to(1001);
    waiter.set_clock(1006);
    let output = waiter.exit();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "{\"event\":\"refused\",\"reason\":\"capacity\",\"semaphore\":\"gpu\",\"capacity\":1,\"live\":1}\n"
    );
    assert_eq!(fixture.root_oid(), root);
}

/// `sem acquire --wait` (git-stunts/locks#14): a slot that expires while a
/// waiter pauses frees its capacity, and the waiter's next pass, on fresh
/// lease time, evicts it and acquires. Synchronized on the FIFO and process
/// exit only.
#[test]
fn sem_acquire_takes_a_slot_freed_by_expiry_during_the_wait() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"], NOW);
    fixture.ok(
        Program::Preview,
        &[
            "sem", "acquire", "gpu", "--job", "a", "--holder", "h", "--ttl", "3",
        ],
        1000,
    );
    let waiter = Waiter::start(&fixture, 1000, "b", "5");
    waiter.paused_to(1001);
    // Slot a expires at 1003, inside the deadline 1005.
    waiter.set_clock(1003);
    let output = waiter.exit();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.starts_with("{\"event\":\"acquired\",\"semaphore\":\"gpu\",\"job\":\"b\""),
        "{stdout}"
    );
    // At 1000, a still-present slot of a would be live and shown.
    let show = fixture.reference(&["sem", "show", "gpu"], 1000);
    assert!(!show.contains("\"job\":\"a\""), "{show}");
    assert!(show.contains("\"job\":\"b\""), "{show}");
}

/// Replace `<root>/clock` with `epoch` in one rename.
fn set_clock(fixture: &Fixture, epoch: u64) {
    let staged = fixture.root.join("clock.next");
    fs::write(&staged, format!("{epoch}\n")).expect("write the clock");
    fs::rename(&staged, fixture.root.join("clock")).expect("replace the clock");
}

fn publication_shim(fixture: &Fixture) -> std::ffi::OsString {
    let shim = fixture.root.join("git");
    fs::write(
        &shim,
        r#"#!/bin/sh
case " $* " in
    *" update-ref "*" --stdin "*)
        if [ "$SEM_PUBLICATION" = denied ]; then
            printf '%s\n' 'fatal: fixture denies publication' >&2
            exit 128
        fi
        PATH="$SEM_REAL_PATH" git "$@" >/dev/null || exit "$?"
        printf '%s\n' committed > "$SEM_READY"
        IFS= read -r _ < "$SEM_RECEIPT"
        exit "$?" ;;
esac
PATH="$SEM_REAL_PATH" exec git "$@"
"#,
    )
    .expect("write publication shim");
    fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).expect("chmod publication shim");
    let original = std::env::var_os("PATH").expect("PATH");
    std::env::join_paths(
        std::iter::once(fixture.root.clone()).chain(std::env::split_paths(&original)),
    )
    .expect("prepend publication shim")
}

#[test]
fn a_fresh_uncertain_acquisition_reports_the_committed_id() {
    assert_uncertain_acquisition(false);
}

#[test]
fn an_uncertain_acquisition_refresh_reports_the_retained_id() {
    assert_uncertain_acquisition(true);
}

fn assert_uncertain_acquisition(refresh: bool) {
    let fixture = Fixture::new();
    fixture.reference(CREATE.args, NOW);
    let initial = refresh.then(|| field(&fixture.reference(ACQUIRE_A.args, NOW), "acquisition"));
    let before = fixture.root_oid();
    let ready = fixture.root.join("committed.ready");
    let receipt = fixture.root.join("receipt.gate");
    assert!(
        Command::new("mkfifo")
            .args([&ready, &receipt])
            .status()
            .expect("mkfifo")
            .success()
    );
    set_clock(&fixture, NOW + 1);
    let child = fixture
        .command(Program::Preview)
        .env("SEM_REAL_PATH", std::env::var_os("PATH").expect("PATH"))
        .env("PATH", publication_shim(&fixture))
        .env("SEM_PUBLICATION", "uncertain")
        .env("SEM_READY", &ready)
        .env("SEM_RECEIPT", &receipt)
        .env("GIT_LOCKS_CLOCK", fixture.root.join("clock"))
        .args(ACQUIRE_A.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start acquiring");
    let (events, next) = std::sync::mpsc::channel();
    let reader = events.clone();
    std::thread::spawn(move || {
        let ready = fs::read_to_string(&ready).expect("read publication announcement");
        let _ = reader.send(Next::Ready(ready));
    });
    std::thread::spawn(move || {
        let _ = events.send(Next::Exit(
            child.wait_with_output().expect("wait for acquire"),
        ));
    });
    match next.recv().expect("publication event") {
        Next::Ready(line) => assert_eq!(line, "committed\n"),
        Next::Exit(output) => panic!("acquire exited before committing: {output:?}"),
    }
    let published = fixture.root_oid();
    set_clock(&fixture, NOW + 11);
    let output = match next.recv().expect("uncertain acquire exit") {
        Next::Exit(output) => output,
        Next::Ready(line) => panic!("acquire published twice: {line}"),
    };
    assert_ne!(published, before, "real Git must change the root");
    assert_eq!(fixture.root_oid(), published);
    let record = fixture.store_git(
        &["cat-file", "blob", "refs/locks/state:sem/gpu/slots/a"],
        None,
        None,
    );
    let acquisition = record
        .lines()
        .find_map(|line| line.strip_prefix("acquisition: "))
        .expect("committed slot's acquisition");
    assert!(!acquisition.is_empty(), "{record}");
    if let Some(initial) = initial {
        assert_eq!(acquisition, initial, "refresh changed acquisition");
    }
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(field(&stderr, "event"), "error");
    assert_eq!(field(&stderr, "reason"), "store-write");
    assert_eq!(
        field(&stderr, "detail"),
        format!(
            "could not publish the state root: the Git call exceeded its 10-second budget and was terminated; whether it published is unknown; attempted acquisition ID: {acquisition}"
        )
    );
    let released = fixture.ok(
        Program::Preview,
        &[
            "sem",
            "release",
            "gpu",
            "--job",
            "a",
            "--acquisition",
            acquisition,
        ],
        NOW + 11,
    );
    assert!(
        released.starts_with("{\"event\":\"released\","),
        "{released}"
    );
    fixture.assert_healthy("after resolving the uncertain acquisition");
}

#[test]
fn a_definite_acquisition_failure_has_no_attempted_id() {
    let fixture = Fixture::new();
    fixture.reference(CREATE.args, NOW);
    let before = fixture.root_oid();
    let output = fixture
        .command(Program::Preview)
        .env("SEM_REAL_PATH", std::env::var_os("PATH").expect("PATH"))
        .env("PATH", publication_shim(&fixture))
        .env("SEM_PUBLICATION", "denied")
        .env("GIT_LOCKS_NOW", NOW.to_string())
        .args(ACQUIRE_A.args)
        .output()
        .expect("run an acquisition whose publication Git refuses");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 stderr");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(field(&stderr, "reason"), "store-write");
    assert_eq!(
        field(&stderr, "detail"),
        "could not publish the state root: fatal: fixture denies publication"
    );
    assert_eq!(fixture.root_oid(), before);
}

/// A preview `sem acquire --wait` on `<root>/clock`, whose pauses are read
/// from `<root>/clock.ready` for as long as it runs.
struct Waiter<'f> {
    fixture: &'f Fixture,
    next: std::sync::mpsc::Receiver<Next>,
}

impl<'f> Waiter<'f> {
    fn start(fixture: &'f Fixture, epoch: u64, job: &str, wait: &str) -> Self {
        set_clock(fixture, epoch);
        let ready = fixture.root.join("clock.ready");
        let made = Command::new("mkfifo")
            .arg(&ready)
            .status()
            .expect("run mkfifo");
        assert!(made.success());
        let child = fixture
            .command(Program::Preview)
            .env("GIT_LOCKS_CLOCK", fixture.root.join("clock"))
            .args([
                "sem", "acquire", "gpu", "--job", job, "--holder", "h", "--wait", wait,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the waiter");
        let (events, next) = std::sync::mpsc::channel();
        let reader = events.clone();
        // Every announcement is read, so a pause the test did not expect
        // arrives as an event instead of blocking the waiter.
        std::thread::spawn(move || {
            while let Ok(line) = fs::read_to_string(&ready) {
                if reader.send(Next::Ready(line)).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let _ = events.send(Next::Exit(child.wait_with_output().expect("wait")));
        });
        Self { fixture, next }
    }

    fn set_clock(&self, epoch: u64) {
        set_clock(self.fixture, epoch);
    }

    /// The waiter's next event must be a pause to `target`.
    fn paused_to(&self, target: u64) {
        match self.next.recv().expect("an event") {
            Next::Ready(line) => assert_eq!(line, format!("{target}\n")),
            Next::Exit(output) => panic!("the waiter exited before waiting: {output:?}"),
        }
    }

    /// The waiter's next event must be its exit.
    fn exit(self) -> Output {
        match self.next.recv().expect("an event") {
            Next::Exit(output) => output,
            Next::Ready(line) => panic!("the waiter paused again: {line}"),
        }
    }
}
