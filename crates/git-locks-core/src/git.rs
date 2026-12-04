//! Git CLI plumbing under the store's isolation policy.
//!
//! Mirrors `store_git` and `g` in `lib/040-the-store.sh`: inherited `GIT_*`
//! variables are removed except `GIT_LOCKS_*`; system and global configuration,
//! replace objects, lazy fetch, protocols and prompts are disabled; hooks and
//! fsmonitor are turned off on the command line; and `LC_ALL=C` keeps Git's
//! output byte-oriented and untranslated.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

/// Variables set on every store Git process, after the inherited ones are filtered.
const ISOLATION: [(&str, &str); 7] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
];

/// Whether an inherited variable survives isolation.
fn inherited(name: &OsStr) -> bool {
    let name = name.as_encoded_bytes();
    !name.starts_with(b"GIT_") || name.starts_with(b"GIT_LOCKS_")
}

/// Runs `git` against one store with a fixed, explicit environment.
pub struct Runner {
    git_dir: Option<PathBuf>,
    environment: Vec<(OsString, OsString)>,
}

impl Runner {
    pub fn new(git_dir: &Path, environment: &[(OsString, OsString)]) -> Self {
        Self {
            git_dir: Some(git_dir.to_path_buf()),
            ..Self::without_repository(environment)
        }
    }

    /// The same isolation with no `--git-dir`, for `git init` of a new store.
    pub fn without_repository(environment: &[(OsString, OsString)]) -> Self {
        let mut kept: Vec<(OsString, OsString)> = environment
            .iter()
            .filter(|(name, _)| {
                inherited(name) && !ISOLATION.iter().any(|(fixed, _)| name == fixed)
            })
            .cloned()
            .collect();
        kept.extend(
            ISOLATION
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        Self {
            git_dir: None,
            environment: kept,
        }
    }

    fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
            ]);
        if let Some(path) = &self.git_dir {
            let mut git_dir = OsString::from("--git-dir=");
            git_dir.push(path);
            command.arg(git_dir);
        }
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Run `git ARGS` to completion with no input.
    pub fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> io::Result<Output> {
        self.command(args).output()
    }

    /// Run `git ARGS` with `input` on stdin, written concurrently with reading
    /// the output so that neither pipe can fill and stall the other.
    pub fn run_with_input(&self, args: &[&str], input: Vec<u8>) -> io::Result<Output> {
        let mut child = self.command(args).stdin(Stdio::piped()).spawn()?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("git stdin is not piped"))?;
        let writer = thread::spawn(move || stdin.write_all(&input));
        let output = child.wait_with_output()?;
        match writer
            .join()
            .map_err(|_| io::Error::other("git stdin writer panicked"))?
        {
            // Git stopped reading because it failed; its status and stderr say why.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe && !output.status.success() => {
                Ok(output)
            }
            Err(error) => Err(error),
            Ok(()) => Ok(output),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolation_filters_inherited_git_variables_and_keeps_git_locks_ones() {
        let environment: Vec<(OsString, OsString)> = [
            ("PATH", "/bin"),
            ("GIT_DIR", "/elsewhere"),
            ("GIT_CONFIG_GLOBAL", "/hostile"),
            ("GIT_LOCKS_STORE", "/store"),
            ("LC_ALL", "en_US.UTF-8"),
        ]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
        let runner = Runner::new(Path::new("/store"), &environment);
        let lookup = |wanted: &str| -> Vec<&OsString> {
            runner
                .environment
                .iter()
                .filter(|(name, _)| name == wanted)
                .map(|(_, value)| value)
                .collect()
        };
        assert_eq!(lookup("PATH"), [&OsString::from("/bin")]);
        assert!(lookup("GIT_DIR").is_empty());
        assert_eq!(lookup("GIT_CONFIG_GLOBAL"), [&OsString::from("/dev/null")]);
        assert_eq!(lookup("GIT_LOCKS_STORE"), [&OsString::from("/store")]);
        assert_eq!(lookup("LC_ALL"), [&OsString::from("C")]);
        assert_eq!(lookup("GIT_NO_REPLACE_OBJECTS"), [&OsString::from("1")]);
    }
}

#[cfg(test)]
mod invocation_tests {
    use super::*;

    /// The whole invocation: an isolated environment replacing the parent's,
    /// hooks and fsmonitor off, and the store as the only repository.
    #[test]
    fn command_is_the_complete_isolated_invocation() {
        let environment: Vec<(OsString, OsString)> = [
            ("PATH", "/bin"),
            ("GIT_CONFIG_NOSYSTEM", "0"),
            ("GIT_ALLOW_PROTOCOL", "file:ssh"),
            ("GIT_LOCKS_NOW", "7"),
        ]
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
        let command = Runner::new(Path::new("/store"), &environment).command(&["ls-tree", "-r"]);
        let mut envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        envs.sort();
        let mut expected: Vec<(String, Option<String>)> = [
            ("GIT_ALLOW_PROTOCOL", ""),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_LOCKS_NOW", "7"),
            ("GIT_NO_LAZY_FETCH", "1"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("LC_ALL", "C"),
            ("PATH", "/bin"),
        ]
        .iter()
        .map(|(name, value)| ((*name).to_owned(), Some((*value).to_owned())))
        .collect();
        expected.sort();
        assert_eq!(envs, expected);
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "--git-dir=/store",
                "ls-tree",
                "-r"
            ]
        );
        assert_eq!(command.get_program(), "git");
    }
}
