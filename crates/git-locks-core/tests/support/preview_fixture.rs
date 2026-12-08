//! Shared subject, store, and process setup for claim and semaphore parity.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Which executable runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Preview,
    Reference,
}

/// A subject repository and its store under a private temporary directory.
pub struct Fixture {
    pub root: PathBuf,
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
pub fn walk(path: &Path) -> Vec<PathBuf> {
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
pub fn base_environment() -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME")
        .collect();
    environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    environment.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    environment.push(("LC_ALL".into(), "C".into()));
    environment
}

impl Fixture {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-preview-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        let fixture = Self { root };
        let init = Command::new("git")
            .env_clear()
            .envs(base_environment())
            .args(["init", "-q", "-b", "main"])
            .current_dir(fixture.subject())
            .output()
            .expect("initialize the subject");
        assert!(init.status.success(), "{init:?}");
        fixture
    }

    pub fn subject(&self) -> PathBuf {
        self.root.join("subject")
    }

    pub fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    /// Prepare a CLI with the fixture's store and isolated environment.
    pub fn command(&self, program: Program) -> Command {
        let mut command = match program {
            Program::Preview => Command::new(env!("CARGO_BIN_EXE_git-locks-preview")),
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
            .env("GIT_LOCKS_STORE", self.store())
            .current_dir(self.subject());
        command
    }
}
