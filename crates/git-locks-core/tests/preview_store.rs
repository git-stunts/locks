//! `git-locks-preview store` beside the Bash reference `bin/git-locks store`
//! (git-stunts/locks#84): a fixture table of store selectors, layouts and
//! failures in which both implementations print identical lines, exit alike and
//! leave identical files; twenty concurrent initializers of one missing store;
//! and store creation under a hostile caller environment that runs no hook.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Barrier};

const PREVIEW: &str = env!("CARGO_BIN_EXE_git-locks-preview");

/// Which executable runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    Preview,
    Reference,
}

/// A fresh, empty, physical (symlink-free) directory, removed when dropped,
/// including when an assertion fails. The same `slot` always names the same
/// path, so a fixture rebuilt there has the same absolute paths.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn root(slot: &str) -> Root {
    let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
    let path = base.join(format!("git-locks-store-{}-{slot}", std::process::id()));
    if path.exists() {
        fs::remove_dir_all(&path).expect("clear the fixture root");
    }
    fs::create_dir(&path).expect("create the fixture root");
    Root(path)
}

/// Every path below `path`, `path` included, without following symbolic links.
fn walk(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    while let Some(next) = pending.pop() {
        if fs::symlink_metadata(&next)
            .expect("stat")
            .file_type()
            .is_dir()
        {
            for entry in fs::read_dir(&next).expect("list a fixture directory") {
                pending.push(entry.expect("entry").path());
            }
        }
        out.push(next);
    }
    out.sort();
    out
}

/// Every path below `root` with its permission bits and, for a file, its
/// bytes: what an implementation left behind.
fn inventory(root: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
    walk(root)
        .into_iter()
        .map(|path| {
            let metadata = fs::symlink_metadata(&path).expect("stat");
            let bytes = if metadata.is_file() {
                fs::read(&path).expect("read")
            } else {
                Vec::new()
            };
            let relative = path.strip_prefix(root).expect("below root").to_path_buf();
            (relative, metadata.permissions().mode() & 0o7777, bytes)
        })
        .collect()
}

/// The environment every run starts from: the parent's, minus every `GIT_*`
/// variable and `HOME`, with system and global Git configuration ignored.
fn base_environment() -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME")
        .collect();
    environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    environment.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    environment.push(("LC_ALL".into(), "C".into()));
    environment
}

/// Run Git for a fixture; it must succeed. Commit dates are fixed so a fixture
/// rebuilt at the same path has the same bytes.
fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .env_clear()
        .envs(base_environment())
        .env("GIT_AUTHOR_DATE", "@1000000 +0000")
        .env("GIT_COMMITTER_DATE", "@1000000 +0000")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .trim_end()
        .to_owned()
}

/// An ordinary repository at `root/subject`.
fn repository(root: &Path) -> PathBuf {
    let subject = root.join("subject");
    fs::create_dir(&subject).expect("create subject");
    git(&subject, &["init", "-q", "-b", "main"]);
    subject
}

/// `store` run by `program` in `cwd` with `environment`.
fn store(program: Program, cwd: &Path, environment: &[(OsString, OsString)]) -> Output {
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
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .arg("store")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .output()
        .expect("run store")
}

/// What a case expects.
enum Expect {
    /// One `store` line naming this path, selector source and self indicator.
    Store {
        path: PathBuf,
        source: &'static str,
        is_self: bool,
    },
    /// One `error` line with this reason, exit 2, nothing on stdout.
    Error(&'static str),
}

/// A built fixture: where `store` runs, its environment, and the outcome.
struct Setup {
    cwd: PathBuf,
    environment: Vec<(OsString, OsString)>,
    expect: Expect,
}

impl Setup {
    fn new(cwd: PathBuf, variables: &[(&str, OsString)], expect: Expect) -> Self {
        let mut environment = base_environment();
        environment.retain(|(name, _)| !variables.iter().any(|(set, _)| name == *set));
        environment.extend(
            variables
                .iter()
                .map(|(name, value)| (OsString::from(name), value.clone())),
        );
        Self {
            cwd,
            environment,
            expect,
        }
    }
}

fn os(path: impl AsRef<Path>) -> OsString {
    path.as_ref().as_os_str().to_owned()
}

fn store_line(path: &Path, source: &str, is_self: bool) -> String {
    let path = path.to_str().expect("a UTF-8 fixture path");
    assert!(
        !path.contains(['"', '\\']) && !path.chars().any(char::is_control),
        "{path}"
    );
    format!("{{\"store\":\"{path}\",\"source\":\"{source}\",\"self\":{is_self}}}\n")
}

/// The reason of a single `error` line.
fn reason(stderr: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(stderr).ok()?;
    let rest = text.strip_prefix("{\"event\":\"error\",\"reason\":\"")?;
    (text.lines().count() == 1).then(|| rest.split('"').next().unwrap_or_default().to_owned())
}

/// Check one outcome against the case's expectation.
fn check(name: &str, program: Program, output: &Output, expect: &Expect) {
    match expect {
        Expect::Store {
            path,
            source,
            is_self,
        } => {
            assert_eq!(
                (
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout)
                ),
                (Some(0), store_line(path, source, *is_self).into()),
                "{name} ({program:?}): {output:?}"
            );
            assert!(output.stderr.is_empty(), "{name} ({program:?}): {output:?}");
            let bare = git(path, &["rev-parse", "--is-bare-repository"]);
            assert!(
                bare == "true" || *is_self,
                "{name} ({program:?}): not a bare store"
            );
        }
        Expect::Error(wanted) => {
            assert_eq!(
                (output.status.code(), reason(&output.stderr)),
                (Some(2), Some((*wanted).to_owned())),
                "{name} ({program:?}): {output:?}"
            );
            assert!(output.stdout.is_empty(), "{name} ({program:?}): {output:?}");
        }
    }
}

/// Build the case twice at the same paths, once per implementation; both must
/// meet the expectation with identical lines and leave identical files. Then
/// the preview runs again on what the reference left. Prints the table row.
fn compare(slot: &str, build: &dyn Fn(&Path) -> Setup) {
    let mut seen = Vec::new();
    let mut root_path = PathBuf::new();
    for program in [Program::Preview, Program::Reference] {
        let fixture = root(slot);
        root_path.clone_from(&fixture.0);
        let setup = build(&root_path);
        let output = store(program, &setup.cwd, &setup.environment);
        check(slot, program, &output, &setup.expect);
        seen.push((output.stdout, output.stderr, inventory(&root_path)));
        if program == Program::Reference {
            let again = store(Program::Preview, &setup.cwd, &setup.environment);
            check(slot, Program::Preview, &again, &setup.expect);
            assert_eq!(again.stdout, seen[1].0, "{slot}: rerun stdout");
            assert_eq!(again.stderr, seen[1].1, "{slot}: rerun stderr");
            assert_eq!(
                inventory(&root_path),
                seen[1].2,
                "{slot}: rerun changed files"
            );
        }
    }
    let (preview, reference) = (&seen[0], &seen[1]);
    assert_eq!(
        String::from_utf8_lossy(&preview.0),
        String::from_utf8_lossy(&reference.0),
        "{slot}: stdout"
    );
    assert_eq!(
        String::from_utf8_lossy(&preview.1),
        String::from_utf8_lossy(&reference.1),
        "{slot}: stderr"
    );
    let paths = |rows: &[(PathBuf, u32, Vec<u8>)]| -> Vec<(PathBuf, u32)> {
        rows.iter()
            .map(|(path, mode, _)| (path.clone(), *mode))
            .collect()
    };
    assert_eq!(paths(&preview.2), paths(&reference.2), "{slot}: files");
    assert_eq!(preview.2, reference.2, "{slot}: file bytes");
    // The fixture table row (`cargo test -- --nocapture`): the same line from both.
    let shown = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .trim_end()
            .replace(&*root_path.to_string_lossy(), "$ROOT")
    };
    println!(
        "| `{slot}` | `{}` | `{}` |",
        shown(&preview.0),
        shown(&preview.1)
    );
}

fn ok(path: PathBuf, source: &'static str, is_self: bool) -> Expect {
    Expect::Store {
        path,
        source,
        is_self,
    }
}

/// The absolute path of `program` on this process's `PATH`.
fn which(program: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|directory| directory.join(program))
        .find(|candidate| {
            fs::metadata(candidate).is_ok_and(|metadata| {
                metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
            })
        })
        .unwrap_or_else(|| panic!("{program} is not on PATH"))
}

/// `variables` plus a caller locale other than `C` (`C.UTF-8`, which the
/// image has, so Bash prints no `setlocale` warning) with `LANGUAGE=de`, and
/// `git` and `mkdir` shims under `root/shim` that answer in German, as
/// gettext would with translations installed, unless the caller forced
/// `LC_ALL=C` as `bin/git-locks` does.
fn translated(
    root: &Path,
    variables: &[(&'static str, OsString)],
) -> Vec<(&'static str, OsString)> {
    let shim = root.join("shim");
    fs::create_dir(&shim).expect("shim directory");
    let scripts = [
        (
            "git",
            "#!/bin/sh\nif [ \"${LC_ALL-}\" != C ]; then\n  case \" $* \" in *' --git-common-dir '*)\n    echo 'fatal: kein Git-Repository (oder irgendeines der Elternverzeichnisse): .git' >&2\n    exit 128 ;;\n  esac\nfi\nexec \"$REAL_GIT\" \"$@\"\n",
        ),
        (
            "mkdir",
            "#!/bin/sh\nif [ \"${LC_ALL-}\" != C ]; then\n  \"$REAL_MKDIR\" \"$@\" 2>/dev/null && exit 0\n  echo 'mkdir: Verzeichnis kann nicht angelegt werden' >&2\n  exit 1\nfi\nexec \"$REAL_MKDIR\" \"$@\"\n",
        ),
    ];
    for (name, script) in scripts {
        let path = shim.join(name);
        fs::write(&path, script).expect("shim");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod shim");
    }
    let mut path = shim.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH"));
    let mut out = vec![
        ("PATH", path),
        ("LC_ALL", "C.UTF-8".into()),
        ("LANGUAGE", "de".into()),
        ("REAL_GIT", os(which("git"))),
        ("REAL_MKDIR", os(which("mkdir"))),
    ];
    out.extend_from_slice(variables);
    out
}

/// A linked worktree of `subject` at `root/linked`.
fn linked(root: &Path, subject: &Path) -> PathBuf {
    git(
        subject,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-qm",
            "fixture",
        ],
    );
    let linked = root.join("linked");
    git(
        subject,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            linked.to_str().expect("UTF-8"),
        ],
    );
    linked
}

/// Builds one fixture under the given root.
type Build = Box<dyn Fn(&Path) -> Setup>;

/// The selector table of the acceptance criteria, its edges and its failures.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one table: each row is a fixture the PR reports"
)]
fn selectors_match_the_reference() {
    let table: Vec<(&str, Build)> = vec![
        (
            "default-with-locks-home",
            Box::new(|root| {
                let subject = repository(root);
                let home = root.join("locks home");
                let expected = home.join(format!("locks{}", subject.display()));
                Setup::new(
                    subject,
                    &[
                        ("HOME", os(root.join("home"))),
                        ("GIT_LOCKS_HOME", os(&home)),
                    ],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "default-with-only-home",
            Box::new(|root| {
                let subject = repository(root);
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    subject,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "absolute-env",
            Box::new(|root| {
                let subject = repository(root);
                let explicit = root.join("explicit.git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&explicit))],
                    ok(explicit, "env", false),
                )
            }),
        ),
        (
            "relative-env",
            Box::new(|root| {
                let subject = repository(root);
                let expected = subject.join(".reservations/store.git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", ".reservations/store.git".into())],
                    ok(expected, "env", false),
                )
            }),
        ),
        (
            "self-env",
            Box::new(|root| {
                let subject = repository(root);
                let expected = subject.join(".git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", "self".into())],
                    ok(expected, "env", true),
                )
            }),
        ),
        (
            "absolute-config",
            Box::new(|root| {
                let subject = repository(root);
                let explicit = root.join("configured.git");
                git(
                    &subject,
                    &["config", "locks.store", explicit.to_str().expect("UTF-8")],
                );
                Setup::new(
                    subject,
                    &[("HOME", os(root.join("home")))],
                    ok(explicit, "config", false),
                )
            }),
        ),
        (
            "relative-config",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", "locks/store.git"]);
                let expected = subject.join("locks/store.git");
                Setup::new(subject, &[], ok(expected, "config", false))
            }),
        ),
        (
            "self-config",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", "self"]);
                let expected = subject.join(".git");
                Setup::new(subject, &[], ok(expected, "config", true))
            }),
        ),
        (
            "env-over-config",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", "self"]);
                let explicit = root.join("explicit.git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&explicit))],
                    ok(explicit, "env", false),
                )
            }),
        ),
        (
            "empty-config-is-default",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", ""]);
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    subject,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "linked-worktree-relative",
            Box::new(|root| {
                let subject = repository(root);
                let cwd = linked(root, &subject).join("nested");
                fs::create_dir(&cwd).expect("nested");
                let expected = subject.join("shared.git");
                Setup::new(
                    cwd,
                    &[("GIT_LOCKS_STORE", "shared.git".into())],
                    ok(expected, "env", false),
                )
            }),
        ),
        (
            "linked-worktree-default",
            Box::new(|root| {
                let subject = repository(root);
                let cwd = linked(root, &subject);
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    cwd,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "linked-worktree-self",
            Box::new(|root| {
                let subject = repository(root);
                let cwd = linked(root, &subject);
                Setup::new(
                    cwd,
                    &[("GIT_LOCKS_STORE", "self".into())],
                    ok(subject.join(".git"), "env", true),
                )
            }),
        ),
        (
            "subdirectory",
            Box::new(|root| {
                let subject = repository(root);
                let cwd = subject.join("a/b");
                fs::create_dir_all(&cwd).expect("subdirectory");
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    cwd,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "outside-default",
            Box::new(|root| {
                let cwd = root.join("outside");
                fs::create_dir(&cwd).expect("outside");
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", cwd.display()));
                Setup::new(
                    cwd,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "outside-relative-env",
            Box::new(|root| {
                let cwd = root.join("outside");
                fs::create_dir(&cwd).expect("outside");
                let expected = cwd.join("relative.git");
                Setup::new(
                    cwd,
                    &[("GIT_LOCKS_STORE", "relative.git".into())],
                    ok(expected, "env", false),
                )
            }),
        ),
        (
            "trailing-slashes",
            Box::new(|root| {
                let subject = repository(root);
                let explicit = root.join("explicit.git");
                let mut selector = os(&explicit);
                selector.push("///");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", selector)],
                    ok(explicit, "env", false),
                )
            }),
        ),
        (
            "relative-locks-home",
            Box::new(|root| {
                let subject = repository(root);
                let expected = subject
                    .join(".locks-home")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_HOME", ".locks-home".into())],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "self-outside-a-repository",
            Box::new(|root| {
                let cwd = root.join("outside");
                fs::create_dir(&cwd).expect("outside");
                Setup::new(
                    cwd,
                    &[("GIT_LOCKS_STORE", "self".into())],
                    Expect::Error("usage"),
                )
            }),
        ),
        (
            "bare-subject-default",
            Box::new(|root| {
                let subject = root.join("subject.git");
                fs::create_dir(&subject).expect("bare subject");
                git(&subject, &["init", "-q", "--bare"]);
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", subject.display()));
                Setup::new(
                    subject,
                    &[("HOME", os(root.join("home")))],
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "bare-subject-self",
            Box::new(|root| {
                let subject = root.join("subject.git");
                fs::create_dir(&subject).expect("bare subject");
                git(&subject, &["init", "-q", "--bare"]);
                Setup::new(
                    subject.clone(),
                    &[("GIT_LOCKS_STORE", "self".into())],
                    ok(subject, "env", true),
                )
            }),
        ),
        (
            "separate-git-dir",
            Box::new(|root| {
                let subject = root.join("subject");
                fs::create_dir(&subject).expect("subject");
                let metadata = root.join("metadata.git");
                git(
                    &subject,
                    &[
                        "init",
                        "-q",
                        &format!("--separate-git-dir={}", metadata.display()),
                    ],
                );
                let expected = metadata.join("relative.git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", "relative.git".into())],
                    ok(expected, "env", false),
                )
            }),
        ),
        (
            "separate-git-dir-self",
            Box::new(|root| {
                let subject = root.join("subject");
                fs::create_dir(&subject).expect("subject");
                let metadata = root.join("metadata.git");
                git(
                    &subject,
                    &[
                        "init",
                        "-q",
                        &format!("--separate-git-dir={}", metadata.display()),
                    ],
                );
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", "self".into())],
                    ok(metadata, "env", true),
                )
            }),
        ),
        (
            "absolute-path-of-the-subject-git-dir",
            Box::new(|root| {
                let subject = repository(root);
                let git_dir = subject.join(".git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&git_dir))],
                    ok(git_dir, "env", true),
                )
            }),
        ),
        (
            "symlinked-store",
            Box::new(|root| {
                let subject = repository(root);
                let real = root.join("real.git");
                fs::create_dir(&real).expect("real");
                git(&real, &["init", "-q", "--bare"]);
                let link = root.join("link.git");
                symlink(&real, &link).expect("symlink");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&link))],
                    ok(link, "env", false),
                )
            }),
        ),
        (
            "dangling-symlink",
            Box::new(|root| {
                let subject = repository(root);
                let link = root.join("link.git");
                symlink(root.join("absent.git"), &link).expect("symlink");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&link))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "store-is-a-file",
            Box::new(|root| {
                let subject = repository(root);
                let file = root.join("store.git");
                fs::write(&file, "not a store\n").expect("file");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&file))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "damaged-head",
            Box::new(|root| {
                let subject = repository(root);
                fs::write(subject.join(".git/HEAD"), "not a ref\n").expect("damage HEAD");
                Setup::new(
                    subject,
                    &[("HOME", os(root.join("home")))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            // A parent that cannot be created: mkdir -p fails. The worker runs
            // as root, so a mode-based unwritable parent is not testable here;
            // test/store-bootstrap.py covers it once claim is ported.
            "parent-is-a-file",
            Box::new(|root| {
                let subject = repository(root);
                let blocker = root.join("blocker");
                fs::write(&blocker, "a file, not a directory\n").expect("blocker");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(blocker.join("store.git")))],
                    Expect::Error("store-write"),
                )
            }),
        ),
        (
            "translated-locale-outside",
            Box::new(|root| {
                let cwd = root.join("outside");
                fs::create_dir(&cwd).expect("outside");
                let expected = root
                    .join("home/.git-stunts")
                    .join(format!("locks{}", cwd.display()));
                Setup::new(
                    cwd,
                    &translated(root, &[("HOME", os(root.join("home")))]),
                    ok(expected, "default", false),
                )
            }),
        ),
        (
            "translated-locale-parent-is-a-file",
            Box::new(|root| {
                let subject = repository(root);
                let blocker = root.join("blocker");
                fs::write(&blocker, "a file, not a directory\n").expect("blocker");
                Setup::new(
                    subject,
                    &translated(root, &[("GIT_LOCKS_STORE", os(blocker.join("store.git")))]),
                    Expect::Error("store-write"),
                )
            }),
        ),
        (
            // `self` compares the selected path with Git's common directory as
            // text: an alias of a bare subject is not reported as self.
            "bare-subject-dot",
            Box::new(|root| {
                let subject = root.join("subject.git");
                fs::create_dir(&subject).expect("bare subject");
                git(&subject, &["init", "-q", "--bare"]);
                let expected = subject.join(".");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", ".".into())],
                    ok(expected, "env", false),
                )
            }),
        ),
        (
            "relative-config-names-the-git-dir",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", ".git"]);
                let expected = subject.join(".git");
                Setup::new(subject, &[], ok(expected, "config", true))
            }),
        ),
        (
            "non-bare-repository",
            Box::new(|root| {
                let subject = repository(root);
                let other = root.join("other");
                fs::create_dir(&other).expect("other");
                git(&other, &["init", "-q"]);
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(other.join(".git")))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "worktree-directory",
            Box::new(|root| {
                let subject = repository(root);
                let other = root.join("other");
                fs::create_dir(&other).expect("other");
                git(&other, &["init", "-q"]);
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", os(&other))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "newline-env",
            Box::new(|root| {
                let subject = repository(root);
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", "wrong.git\n".into())],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "newline-config",
            Box::new(|root| {
                let subject = repository(root);
                git(&subject, &["config", "locks.store", "wrong.git\n"]);
                Setup::new(subject, &[], Expect::Error("store-read"))
            }),
        ),
        (
            "newline-locks-home",
            Box::new(|root| {
                let subject = repository(root);
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_HOME", os(root.join("wrong\n")))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "newline-subject",
            Box::new(|root| {
                let cwd = root.join("name\n");
                fs::create_dir(&cwd).expect("newline directory");
                Setup::new(
                    cwd,
                    &[("HOME", os(root.join("home")))],
                    Expect::Error("store-read"),
                )
            }),
        ),
        (
            "non-utf8-store",
            Box::new(|root| {
                let subject = repository(root);
                let mut selector = os(root).into_vec();
                selector.extend_from_slice(b"/\xff.git");
                Setup::new(
                    subject,
                    &[("GIT_LOCKS_STORE", OsString::from_vec(selector))],
                    Expect::Error("usage"),
                )
            }),
        ),
        (
            "missing-home",
            Box::new(|root| {
                let subject = repository(root);
                Setup::new(subject, &[], Expect::Error("store-read"))
            }),
        ),
    ];
    for (slot, build) in &table {
        compare(slot, build.as_ref());
    }
}

/// Deterministic Unicode directory names for the default store path.
#[test]
fn unicode_directory_names_match_the_reference() {
    const POOL: [char; 12] = [
        'é', 'ß', 'Ω', 'ж', '名', '前', '✓', '🔒', 'ı', 'ǅ', ' ', 'a',
    ];
    let mut state: u64 = 0x2545_F491_4F6C_DD1D;
    for index in 0..6 {
        let name: String = (0..5)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                POOL[usize::try_from(state % 12).expect("index")]
            })
            .collect();
        let name = format!("{name}{index}");
        compare(&format!("unicode-{index}"), &|root: &Path| {
            let subject = root.join(&name);
            fs::create_dir(&subject).expect("subject");
            git(&subject, &["init", "-q"]);
            let expected = root
                .join("home/.git-stunts")
                .join(format!("locks{}", subject.display()));
            Setup::new(
                subject,
                &[("HOME", os(root.join("home")))],
                ok(expected, "default", false),
            )
        });
    }
}

/// Twenty concurrent `store` runs against one missing path publish exactly
/// one valid bare store and leave no initialization directory behind.
#[test]
fn concurrent_initializers_publish_one_store() {
    let fixture = root("concurrent");
    let root_path = fixture.0.clone();
    let subject = repository(&root_path);
    let target = root_path.join("parent/store.git");
    let mut environment = base_environment();
    environment.push(("GIT_LOCKS_STORE".into(), os(&target)));
    let environment = Arc::new(environment);
    let start = Arc::new(Barrier::new(20));
    let runners: Vec<_> = (0..20)
        .map(|_| {
            let (environment, start, subject) = (
                Arc::clone(&environment),
                Arc::clone(&start),
                subject.clone(),
            );
            std::thread::spawn(move || {
                start.wait();
                store(Program::Preview, &subject, &environment)
            })
        })
        .collect();
    let expected = store_line(&target, "env", false);
    for runner in runners {
        let output = runner.join().expect("runner");
        assert_eq!(
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stdout)
            ),
            (Some(0), expected.as_str().into()),
            "{output:?}"
        );
        assert!(output.stderr.is_empty(), "{output:?}");
    }
    assert_eq!(git(&target, &["rev-parse", "--is-bare-repository"]), "true");
    let leftovers: Vec<PathBuf> = walk(&root_path)
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.as_encoded_bytes().starts_with(b".git-locks.init."))
        })
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let parent: Vec<OsString> = fs::read_dir(root_path.join("parent"))
        .expect("parent")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(parent, ["store.git"]);
}

/// A gated initializer and any children in the process group owned by the fixture.
struct Initializer(Option<Child>);

fn signal_initializer(child: &Child, signal: &str) -> bool {
    Command::new("kill")
        .args(["-s", signal, "--", &format!("-{}", child.id())])
        .status()
        .expect("signal the initializer's group")
        .success()
}

impl Drop for Initializer {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = signal_initializer(&child, "KILL");
            let _ = child.wait();
        }
    }
}

fn publish_winning_claim(
    subject: &Path,
    target: &Path,
    environment: &[(OsString, OsString)],
) -> Vec<(PathBuf, u32, Vec<u8>)> {
    let won = Command::new(PREVIEW)
        .env_clear()
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .args(["claim", "--job", "winner", "--holder", "alice", "winner.md"])
        .current_dir(subject)
        .output()
        .expect("another initializer claims a path");
    assert!(won.status.success(), "{won:?}");
    assert!(!git(target, &["rev-parse", "refs/locks/state"]).is_empty());
    inventory(target)
}

fn bootstrap_shim(root: &Path, before_publish: bool) -> (OsString, OsString) {
    let shim = root.join("shim");
    fs::create_dir(&shim).expect("shim directory");
    let (program, script) = if before_publish {
        (
            "mv",
            r#"#!/usr/bin/env bash
printf '%s\n' "${@: -2:1}" >"${BOOTSTRAP_GATE}.ready"
read -r _ <"${BOOTSTRAP_GATE}.release"
PATH="${BOOTSTRAP_PATH}" exec mv "$@"
"#,
        )
    } else {
        (
            "git",
            r#"#!/usr/bin/env bash
if [[ " $* " == *' init -q --bare '* ]]; then
  printf '%s\n' "${!#}" >"${BOOTSTRAP_GATE}.ready"
  read -r _ <"${BOOTSTRAP_GATE}.release"
fi
PATH="${BOOTSTRAP_PATH}" exec git "$@"
"#,
        )
    };
    let executable = shim.join(program);
    fs::write(&executable, script).expect("write bootstrap shim");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).expect("chmod shim");
    let path = std::env::var_os("PATH").expect("PATH");
    let shim_path = std::env::join_paths(std::iter::once(shim).chain(std::env::split_paths(&path)))
        .expect("shim PATH");
    (path, shim_path)
}

fn cancelled_initialization(
    signal: &str,
    expected_status: i32,
    another_wins: bool,
    before_publish: bool,
) {
    let fixture = root(&format!(
        "bootstrap-{signal}-{another_wins}-{before_publish}"
    ));
    let subject = repository(&fixture.0);
    let parent = fixture.0.join("stores");
    let target = parent.join("store.git");
    fs::create_dir(&parent).expect("parent");
    let other = parent.join(".git-locks.init.other");
    fs::create_dir(&other).expect("another invocation's preparation");
    fs::write(other.join("owner"), "another initializer").expect("other owner's marker");
    let untouched = inventory(&other);

    let gate = fixture.0.join("init");
    let ready = gate.with_extension("ready");
    let release = gate.with_extension("release");
    assert!(
        Command::new("mkfifo")
            .args([&ready, &release])
            .status()
            .expect("mkfifo")
            .success()
    );
    let (path, shim_path) = bootstrap_shim(&fixture.0, before_publish);
    let mut environment = base_environment();
    environment.push(("GIT_LOCKS_STORE".into(), os(&target)));

    let mut initializer = Initializer(Some(
        Command::new(PREVIEW)
            .env_clear()
            .envs(environment.clone())
            .env("PATH", shim_path)
            .env("BOOTSTRAP_PATH", path)
            .env("BOOTSTRAP_GATE", &gate)
            .arg("store")
            .current_dir(&subject)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("start private initialization"),
    ));
    let prepared = fs::read_to_string(&ready).expect("initializer reached its gate");
    let prepared = PathBuf::from(prepared.trim_end());
    assert!(
        prepared.is_dir() && prepared.parent() == Some(parent.as_path()),
        "{}",
        prepared.display()
    );
    assert_ne!(prepared, other);
    assert!(
        !target.exists(),
        "the stopped initializer already published"
    );

    if before_publish {
        assert!(prepared.join("HEAD").is_file());
        eprintln!("private store is ready and the publication helper reached its gate");
    }
    let winner = another_wins.then(|| publish_winning_claim(&subject, &target, &environment));

    assert!(signal_initializer(
        initializer.0.as_ref().expect("running initializer"),
        signal
    ));
    let result = initializer
        .0
        .take()
        .expect("initializer")
        .wait_with_output()
        .expect("wait for cancellation");
    assert!(!prepared.exists(), "{signal} leaked {}", prepared.display());
    assert_eq!(result.status.code(), Some(expected_status), "{result:?}");
    assert!(result.stdout.is_empty(), "{result:?}");
    assert_eq!(inventory(&other), untouched, "another preparation changed");
    if let Some(winner) = winner {
        assert_eq!(inventory(&target), winner, "the winning store changed");
    } else {
        assert!(!target.exists(), "cancellation published a store");
        let retry = store(Program::Preview, &subject, &environment);
        assert!(retry.status.success(), "{retry:?}");
        assert_eq!(git(&target, &["rev-parse", "--is-bare-repository"]), "true");
    }
}

#[test]
fn cancelled_bootstrap_int_leaves_no_store_and_can_retry() {
    cancelled_initialization("INT", 130, false, false);
}

#[test]
fn cancelled_bootstrap_term_leaves_no_store_and_can_retry() {
    cancelled_initialization("TERM", 143, false, false);
}

#[test]
fn cancelled_bootstrap_int_preserves_another_initializers_store() {
    cancelled_initialization("INT", 130, true, false);
}

#[test]
fn cancelled_bootstrap_term_preserves_another_initializers_store() {
    cancelled_initialization("TERM", 143, true, false);
}

#[test]
fn cancelled_bootstrap_cannot_publish_while_the_move_is_blocked() {
    cancelled_initialization("TERM", 143, false, true);
}

/// A caller's `GIT_DIR`, `GIT_INDEX_FILE`, global hooks, `core.hooksPath` and
/// hook templates neither run nor reach the new store.
#[test]
fn creation_runs_no_hook_in_a_hostile_environment() {
    for program in [Program::Preview, Program::Reference] {
        let fixture = root(&format!("hooks-{program:?}"));
        let root_path = fixture.0.clone();
        let subject = repository(&root_path);
        let marker = root_path.join("hook-ran");
        let hooks = root_path.join("hooks");
        let template = root_path.join("template");
        for directory in [&hooks, &template.join("hooks")] {
            fs::create_dir_all(directory).expect("hooks directory");
            for name in [
                "reference-transaction",
                "post-checkout",
                "post-index-change",
            ] {
                let hook = directory.join(name);
                fs::write(
                    &hook,
                    format!("#!/bin/sh\necho \"$0\" >> '{}'\n", marker.display()),
                )
                .expect("hook");
                fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
            }
        }
        let global = root_path.join("global.config");
        fs::write(
            &global,
            format!(
                "[core]\n\thooksPath = {}\n[init]\n\ttemplateDir = {}\n",
                hooks.display(),
                template.display()
            ),
        )
        .expect("global config");
        let target = root_path.join("store.git");
        let setup = Setup::new(
            subject.clone(),
            &[
                ("GIT_LOCKS_STORE", os(&target)),
                ("GIT_DIR", os(subject.join(".git"))),
                ("GIT_INDEX_FILE", os(root_path.join("elsewhere.index"))),
                ("GIT_CONFIG_GLOBAL", os(&global)),
                ("GIT_TEMPLATE_DIR", os(&template)),
                ("HOME", os(root_path.join("home"))),
            ],
            ok(target.clone(), "env", false),
        );
        // Calibration: plain Git with this environment copies the template's
        // hooks and runs the configured reference-transaction hook.
        let calibration = root_path.join("calibration.git");
        let plain = Command::new("git")
            .env_clear()
            .envs(setup.environment.iter().map(|(name, value)| (name, value)))
            .env_remove("GIT_DIR")
            .args(["init", "-q", "--bare"])
            .arg(&calibration)
            .output()
            .expect("plain git init");
        assert!(plain.status.success(), "{plain:?}");
        assert!(calibration.join("hooks/reference-transaction").exists());
        assert!(marker.exists(), "calibration: plain git init ran no hook");
        fs::remove_file(&marker).expect("reset the hook marker");
        let output = store(program, &setup.cwd, &setup.environment);
        check("hostile environment", program, &output, &setup.expect);
        assert!(!marker.exists(), "{program:?}: a hook ran");
        // An absent hooks/ directory is as good as an empty one; any other
        // read error is a failure, not an empty listing.
        let leaked: Vec<PathBuf> = match fs::read_dir(target.join("hooks")) {
            Ok(entries) => entries.map(|entry| entry.expect("entry").path()).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("{program:?}: cannot list the store's hooks: {error}"),
        };
        assert!(leaked.is_empty(), "{program:?}: {leaked:?}");
        assert!(!root_path.join("elsewhere.index").exists());
    }
}
