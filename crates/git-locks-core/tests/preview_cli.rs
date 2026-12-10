//! Drives the `git-locks-preview` binary as a caller does, beside the Bash
//! reference `bin/git-locks`: help, version and schema match the reference;
//! every argument error is one short `usage` line with nothing on stdout and no
//! filesystem effect, and environment refusals give the reference's reason
//! and exit status
//! (git-stunts/locks#68). `test/input-contract.py` runs the whole fixture
//! catalogue against the preview through `LOCKS_TEST_CANDIDATE`.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Environment variables a case sets.
type Variables<'a> = Vec<(&'a str, &'a Path)>;

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");

/// The contract's bound on a diagnostic, besides the escaped value it quotes.
const DIAGNOSTIC_LIMIT: usize = 512;

fn escaped_argument(argument: &str) -> String {
    let mut encoded = String::new();
    for character in argument.chars() {
        match character {
            '"' => encoded.push_str(r#"\""#),
            '\\' => encoded.push_str(r"\\"),
            '\n' => encoded.push_str(r"\n"),
            '\r' => encoded.push_str(r"\r"),
            '\t' => encoded.push_str(r"\t"),
            '\0'..='\x1f' | '\x7f' => {
                write!(encoded, r"\u{:04x}", u32::from(character)).expect("write to String");
            }
            _ => encoded.push(character),
        }
    }
    encoded
}

fn diagnostic_fits(line: &str, args: &[&str]) -> bool {
    let detail = line
        .strip_prefix(r#"{"event":"error","reason":"usage","detail":""#)
        .and_then(|value| value.strip_suffix("\"}"))
        .unwrap_or_default();
    // Quotes around the value can be literal apostrophes or JSON-escaped double quotes.
    let quoted = args
        .iter()
        .map(|argument| escaped_argument(argument))
        .filter(|encoded| {
            detail.contains(&format!("'{encoded}'"))
                || detail.contains(&format!(r#"\"{encoded}\""#))
        })
        .map(|encoded| encoded.len())
        .max()
        .unwrap_or(0);
    line.len() < DIAGNOSTIC_LIMIT + quoted
}

#[test]
fn rejects_an_oversized_diagnostic_that_quotes_no_argument() {
    let argument = "\u{1}".repeat(200);
    let line = format!(
        "{{\"event\":\"error\",\"reason\":\"usage\",\"detail\":\"job id {}\"}}",
        "x".repeat(1400),
    );
    assert!(!diagnostic_fits(&line, &["claim", "--job", &argument]));
}

#[test]
fn counts_the_bytes_of_a_double_quoted_escaped_argument() {
    let argument = "\u{1}".repeat(200);
    let line = format!(
        r#"{{"event":"error","reason":"usage","detail":"job id \"{}\" must match the name grammar"}}"#,
        r"\u0001".repeat(200),
    );
    assert!(diagnostic_fits(&line, &["claim", "--job", &argument]));
}

/// A private directory, removed when dropped, holding an empty `subject`
/// directory that commands run in. Nothing else may appear in it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("git-locks-preview-{}-{n}", std::process::id()));
            if fs::create_dir(&path).is_ok() {
                fs::create_dir(path.join("subject")).expect("create the subject directory");
                return Self(path);
            }
        }
    }

    /// A `GIT_LOCKS_HOME` that does not exist and must still not exist afterwards.
    fn home(&self) -> PathBuf {
        self.0.join("locks-home")
    }

    /// The names in the scratch directory: only `subject` when nothing was created.
    fn contents(&self) -> Vec<OsString> {
        let mut names: Vec<OsString> = fs::read_dir(&self.0)
            .expect("list scratch")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Which executable runs.
#[derive(Clone, Copy, Debug)]
enum Program {
    Preview,
    Reference,
}

/// One run in `scratch/subject` with the parent environment minus every `GIT_*`
/// variable and `HOME`, plus `variables`, and `input` on stdin.
fn run(
    program: Program,
    scratch: &Scratch,
    args: &[&str],
    variables: &[(&str, &Path)],
    input: &[u8],
) -> Output {
    let mut command = match program {
        Program::Preview => Command::new(PREVIEW),
        Program::Reference => {
            let mut bash = Command::new("bash");
            bash.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"));
            bash
        }
    };
    command.env_clear();
    for (name, value) in std::env::vars_os() {
        if !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME" {
            command.env(name, value);
        }
    }
    command
        .env("LC_ALL", "C")
        .envs(variables.iter().copied())
        .args(args)
        .current_dir(scratch.0.join("subject"));
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the command");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input)
        .expect("write stdin");
    child.wait_with_output().expect("wait for the command")
}

fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec())
        .expect("UTF-8 output")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The `reason` of a single `error` line, or a description of what is there instead.
fn reason(output: &Output) -> String {
    let stderr = lines(&output.stderr);
    match stderr.as_slice() {
        [line] if line.starts_with("{\"event\":\"error\",\"reason\":\"") => line
            ["{\"event\":\"error\",\"reason\":\"".len()..]
            .split('"')
            .next()
            .unwrap_or_default()
            .to_owned(),
        _ => format!("not one error line: {stderr:?}"),
    }
}

/// The preview's argument diagnostics, each with text its `detail` must contain.
const ARGUMENT_ERRORS: &[(&[&str], &str)] = &[
    (&["claim"], "--job"),
    (&["claim", "--job", "j", "--holder", "h"], "<path>"),
    (&["claim", "--job", "j", "p"], "--holder"),
    (&["claim", "--job"], "--job"),
    (
        &["claim", "--job", "j", "--holder", "h", "--ttl", "abc", "p"],
        "--ttl",
    ),
    (
        &["claim", "--job", "j", "--holder", "h", "--ttl", "0", "p"],
        "--ttl",
    ),
    (
        &[
            "claim",
            "--job",
            "j",
            "--holder",
            "h",
            "--ttl",
            "9223372036854775808",
            "p",
        ],
        "--ttl",
    ),
    (
        &["claim", "--job", "j", "--holder", "h", "--ttl", "-5", "p"],
        "--ttl",
    ),
    (&["claim", "--job", "j", "--holder", "a\nb", "p"], "holder"),
    (&["claim", "--job", "j", "--holder", "", "p"], "--holder"),
    (
        &["claim", "--job", "j", "--holder", "h", "--bogus", "p"],
        "--bogus",
    ),
    (&["claim", "--job", "a/b", "--holder", "h", "p"], "a/b"),
    (
        &["release", "--job", "j", "--acquisition", ""],
        "--acquisition",
    ),
    (&["release", "--job", "j", "--record", "abc"], "--record"),
    (&["release"], "--job"),
    (&["check"], "<path>"),
    (&["check", "--bogus"], "--bogus"),
    (&["check", ""], "an empty path"),
    (&["check", "a\nb"], "<path>"),
    (
        &["claim", "--job", "j", "--holder", "h", "./"],
        "an empty path",
    ),
    (&["list", "extra"], "extra"),
    (&["sweep", "--bogus"], "--bogus"),
    (&["store", "extra"], "extra"),
    (&["show"], "--job"),
    (&["ttl", "--job", "j", "--ttl", "5"], "--ttl"),
    (&["extend", "--job", "j"], "--ttl"),
    (&["with", "--job", "j", "--holder", "h", "p"], "--"),
    (
        &["with", "--job", "j", "--holder", "h", "p", "--"],
        "<command>",
    ),
    (
        &["with", "--job", "j", "--holder", "h", "--", "true"],
        "--sem",
    ),
    (
        &[
            "with", "--job", "j", "--holder", "h", "--sem", "pool*0", "--", "true",
        ],
        "count",
    ),
    (
        &["with", "--job", "j", "--holder", "h", "/x", "--", "true"],
        "/x",
    ),
    (
        &[
            "with",
            "--job",
            "j",
            "--holder",
            "h",
            "--wait",
            "9223372036854775807",
            "p",
            "--",
            "true",
        ],
        "--wait",
    ),
    (&["doctor", "extra"], "extra"),
    (&["migrate"], "--offline"),
    (&["migrate", "--bogus"], "--bogus"),
    (&["store", "--bogus"], "--bogus"),
    (&["gc"], "--offline"),
    (&["gc", "--offline", "--now"], "--now"),
    (&["gc", "extra"], "extra"),
    (&["recover", "--backup", "b"], "--offline"),
    (&["recover", "--offline"], "--backup"),
    (&["recover", "--offline", "--backup"], "--backup"),
    (&["recover", "--offline", "--backup", ""], "--backup"),
    (
        &["recover", "--offline", "--backup", "b", "--backup", "c"],
        "--backup",
    ),
    (&["recover", "--offline", "--bogus"], "--bogus"),
    (&["sem"], "sem"),
    (&["sem", "bogus"], "bogus"),
    (&["sem", "create", "s"], "--capacity"),
    (
        &[
            "sem",
            "acquire",
            "s",
            "--job",
            "j",
            "--holder",
            "h",
            "--record",
            "0000000000000000000000000000000000000000",
        ],
        "--record",
    ),
    (&["sem", "show", "s", "--job", "j"], "--job"),
    (&["sem", "delete"], "<name>"),
    (&["version", "extra"], "extra"),
    (&["schema", "--bogus"], "--bogus"),
];

#[test]
fn existing_store_is_only_a_value_position_in_preview_help_scanning() {
    let scratch = Scratch::new();
    for value in ["--help", "-h", "/store"] {
        let output = run(
            Program::Preview,
            &scratch,
            &[
                "with",
                "--job",
                "j",
                "--holder",
                "h",
                "--existing-store",
                value,
                "p",
                "--",
                "true",
            ],
            &[],
            b"",
        );
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(lines(&output.stderr).len(), 1);
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("unknown option '--existing-store'")
        );
    }
    let actual = run(
        Program::Preview,
        &scratch,
        &["with", "--existing-store", "/store", "--help"],
        &[],
        b"",
    );
    let help = run(Program::Preview, &scratch, &["with", "--help"], &[], b"");
    assert!(actual.status.success() && actual.stderr.is_empty());
    assert_eq!(actual.stdout, help.stdout);
    assert_eq!(scratch.contents(), ["subject"]);
}

fn preview_help(reference: Vec<u8>) -> Vec<u8> {
    String::from_utf8(reference)
        .expect("UTF-8 help")
        .replace(" [--existing-store <path>]", "")
        .replace(
            " --existing-store binds to the named bare repository at the current directory.",
            "",
        )
        .into_bytes()
}

#[test]
fn help_version_and_schema_match_the_reference() {
    let scratch = Scratch::new();
    let mut cases: Vec<Vec<&str>> = vec![
        vec!["help"],
        vec!["--help"],
        vec!["-h"],
        vec!["help", "extra"],
        vec!["version"],
        vec!["--version"],
        vec!["schema"],
    ];
    for command in [
        "claim", "batch", "release", "check", "list", "sweep", "store", "show", "ttl", "extend",
        "with", "doctor", "migrate", "recover", "gc", "sem",
    ] {
        cases.push(vec![command, "--help"]);
        cases.push(vec![command, "-h"]);
    }
    for args in &cases {
        let preview = run(Program::Preview, &scratch, args, &[], b"");
        let reference = run(Program::Reference, &scratch, args, &[], b"");
        assert_eq!(preview.status.code(), Some(0), "{args:?}: {preview:?}");
        assert!(preview.stderr.is_empty(), "{args:?}: {preview:?}");
        assert_eq!(lines(&preview.stdout).len(), 1, "{args:?}: {preview:?}");
        let expected = if args[0] == "with" {
            let usage = String::from_utf8(preview_help(reference.stdout)).expect("UTF-8 help");
            assert!(usage.contains(" [--sem "), "{usage}");
            usage
                .replacen(" [--sem ", " [--renew] [--sem ", 1)
                .into_bytes()
        } else if matches!(args[0], "help" | "--help" | "-h") {
            preview_help(reference.stdout)
        } else {
            reference.stdout
        };
        assert_eq!(preview.stdout, expected, "{args:?}");
    }
    for command in ["version", "schema", "help"] {
        for help in ["--help", "-h"] {
            let preview = run(Program::Preview, &scratch, &[command, help], &[], b"");
            let expected = if command == "help" {
                preview_help(run(Program::Reference, &scratch, &["help"], &[], b"").stdout)
            } else {
                format!("{{\"event\":\"usage\",\"usage\":\"usage: git locks {command}\"}}\n")
                    .into_bytes()
            };
            assert_eq!(
                (preview.status.code(), &preview.stdout),
                (Some(0), &expected),
                "{command} {help}"
            );
        }
    }
    assert_eq!(scratch.contents(), ["subject"]);
}

/// `jq -c .` of a JSON document whose strings need no re-escaping: every byte
/// outside a string that is whitespace is dropped.
fn compact(json: &str) -> String {
    let (mut out, mut in_string, mut escaped) = (String::new(), false, false);
    for character in json.chars() {
        if in_string {
            in_string = escaped || character != '"';
            escaped = !escaped && character == '\\';
        } else if character.is_ascii_whitespace() {
            continue;
        } else {
            in_string = character == '"';
        }
        out.push(character);
    }
    out
}

#[test]
fn schema_is_the_repository_schema_on_one_line() {
    let scratch = Scratch::new();
    let schema = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/git-locks.schema.json"),
    )
    .expect("read the schema");
    let preview = run(Program::Preview, &scratch, &["schema"], &[], b"");
    assert_eq!(
        String::from_utf8(preview.stdout).expect("UTF-8"),
        compact(&schema) + "\n"
    );
}

#[test]
fn argument_errors_are_one_short_line_with_no_filesystem_effect() {
    let escaped_job = "\u{1}".repeat(200);
    let escaped_job_args = ["claim", "--job", &escaped_job, "--holder", "h", "p"];
    let mut cases: Vec<(&[&str], &str, &[u8])> = ARGUMENT_ERRORS
        .iter()
        .map(|(args, names)| (*args, *names, &b""[..]))
        .collect();
    cases.push((&escaped_job_args, "job id", b""));
    cases.push((&["batch"], "records", b""));
    cases.push((&["batch", "extra"], "extra", b""));
    cases.push((
        &["batch"],
        "--ttl",
        b"job: j\nholder: h\nttl: 9223372036854775807\npaths:\nx\n",
    ));
    for (args, names, input) in cases {
        let scratch = Scratch::new();
        let home = scratch.home();
        let output = run(
            Program::Preview,
            &scratch,
            args,
            &[("GIT_LOCKS_HOME", &home), ("HOME", &scratch.0)],
            input,
        );
        let stderr = lines(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert_eq!(reason(&output), "usage", "{args:?}");
        assert!(
            stderr[0].contains(names),
            "{args:?} does not name {names:?}: {}",
            stderr[0]
        );
        assert!(
            diagnostic_fits(&stderr[0], args),
            "{args:?}: {} bytes",
            stderr[0].len()
        );
        assert_eq!(scratch.contents(), ["subject"], "{args:?}");
    }
}

#[test]
fn empty_identifiers_name_the_role_and_with_runs_nothing() {
    let scratch = Scratch::new();
    let home = scratch.home();
    let subject = scratch.0.join("subject");
    let marker = subject.join("command-ran");
    let init = Command::new("git")
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["init", "-q", "-b", "main"])
        .current_dir(subject)
        .output()
        .expect("initialize the subject repository");
    assert!(init.status.success(), "{init:?}");
    let cases: &[(&[&str], &str)] = &[
        (&["claim", "--job", "", "--holder", "h", "p"], "job id ''"),
        (
            &["claim", "--job", "j", "--holder", "h", "--parent", "", "p"],
            "parent id ''",
        ),
        (
            &[
                "with",
                "--job",
                "j",
                "--holder",
                "h",
                "--parent",
                "",
                "p",
                "--",
                "sh",
                "-c",
                "touch command-ran",
            ],
            "parent id ''",
        ),
        (&["sem", "show", ""], "semaphore name ''"),
    ];
    for (args, name) in cases {
        let output = run(
            Program::Preview,
            &scratch,
            args,
            &[("GIT_LOCKS_HOME", &home)],
            b"",
        );
        let detail = format!("{name} must match [A-Za-z0-9][A-Za-z0-9._-]*");
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert_eq!(
            lines(&output.stderr),
            [format!(
                r#"{{"event":"error","reason":"usage","detail":"{detail}"}}"#
            )],
            "{args:?}"
        );
    }
    let output = run(
        Program::Preview,
        &scratch,
        &["with", "--job", "j", "--holder", "h", "p", "--parent"],
        &[("GIT_LOCKS_HOME", &home)],
        b"",
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        lines(&output.stderr),
        [r#"{"event":"error","reason":"usage","detail":"--parent needs a value"}"#]
    );
    assert!(!marker.exists(), "with launched the wrapped command");
    assert_eq!(scratch.contents(), ["subject"]);
}

#[test]
fn list_no_init_leaves_a_default_store_absent() {
    let scratch = Scratch::new();
    let home = scratch.home();
    let variables = [
        ("GIT_LOCKS_HOME", home.as_path()),
        ("HOME", scratch.0.as_path()),
    ];
    let args = &["list", "--no-init"];
    let reference = run(Program::Reference, &scratch, args, &variables, b"");
    assert_eq!(reference.status.code(), Some(1));
    assert!(reference.stdout.is_empty());
    assert_eq!(scratch.contents(), ["subject"]);

    let preview = run(Program::Preview, &scratch, args, &variables, b"");
    assert_eq!(preview.status.code(), reference.status.code());
    assert_eq!(preview.stdout, reference.stdout);
    assert_eq!(preview.stderr, reference.stderr);
    assert_eq!(scratch.contents(), ["subject"]);
}

#[test]
fn environment_refusals_match_the_reference() {
    let claim: &[&str] = &["claim", "--job", "j", "--holder", "h", "p"];
    let probe = Scratch::new();
    let store = probe.0.join("store.git");
    let abc = Path::new("abc");
    let one = Path::new("1");
    let cases: Vec<(&[&str], Variables)> = vec![
        (claim, vec![]),
        (&["list"], vec![]),
        (&["sem", "list"], vec![]),
        (
            claim,
            vec![("GIT_LOCKS_STORE", &store), ("GIT_LOCKS_NOW", abc)],
        ),
        (
            claim,
            vec![
                ("GIT_LOCKS_STORE", &store),
                ("GIT_LOCKS_NOW", abc),
                ("GIT_LOCKS_TEST_HOOKS", one),
            ],
        ),
        (
            &["sweep"],
            vec![
                ("GIT_LOCKS_STORE", &store),
                ("GIT_LOCKS_NOW", abc),
                ("GIT_LOCKS_TEST_HOOKS", one),
            ],
        ),
    ];
    for (args, variables) in &cases {
        let mut seen = Vec::new();
        for program in [Program::Reference, Program::Preview] {
            let scratch = Scratch::new();
            let output = run(program, &scratch, args, variables, b"");
            assert!(output.stdout.is_empty(), "{program:?} {args:?}: {output:?}");
            assert_eq!(scratch.contents(), ["subject"], "{program:?} {args:?}");
            seen.push((output.status.code(), reason(&output)));
        }
        assert_eq!(seen[0], seen[1], "{args:?} {variables:?}");
        assert_eq!(seen[0].0, Some(2), "{args:?} {variables:?}");
    }
    assert!(!store.exists());
}
