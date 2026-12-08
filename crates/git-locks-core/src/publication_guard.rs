//! Non-expiring exclusion for cooperative repository ref publishers.

use std::ffi::OsString;
use std::fmt::{self, Write as _};
use std::fs::{File, canonicalize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::git::Runner;

const GUARD_PREFIX: &str = "refs/git-locks-publication/";
const NON_SHARED_NAMESPACES: &[&str] = &[
    "locks",
    "git-locks-publication",
    "bisect",
    "rewritten",
    "worktree",
];
const UPDATE_REF: &[&str] = &[
    "-c",
    "core.filesRefLockTimeout=0",
    "-c",
    "core.packedRefsTimeout=0",
    "update-ref",
    "--no-deref",
    "--stdin",
];

/// Why a caller could not obtain publication authority.
#[derive(Debug)]
pub enum GuardAcquireError {
    /// The repository's publication guard is already owned.
    Contended,
    /// This platform, repository layout, or resource name is unsupported.
    Unsupported,
    /// A Git or filesystem operation failed without yielding a usable guard.
    Unavailable(io::Error),
}

impl fmt::Display for GuardAcquireError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contended => formatter.write_str("publication resource is already held"),
            Self::Unsupported => formatter.write_str("publication guard is unsupported here"),
            Self::Unavailable(error) => write!(formatter, "publication guard unavailable: {error}"),
        }
    }
}

impl std::error::Error for GuardAcquireError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unavailable(error) => Some(error),
            Self::Contended | Self::Unsupported => None,
        }
    }
}

impl From<io::Error> for GuardAcquireError {
    fn from(error: io::Error) -> Self {
        Self::Unavailable(error)
    }
}

/// The known result of a protected transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationOutcome {
    /// Git acknowledged the commit and reached a terminal state.
    Committed,
    /// Commit was never dispatched.
    NotCommitted,
    /// Commit may have been dispatched, and Git did not establish the outcome.
    Indeterminate,
}

/// An expected-value update, deletion, or assertion on a repository-shared Git ref.
pub struct PublicationRefEdit {
    name: String,
    operation: RefOperation,
}

enum RefOperation {
    Create(String),
    Replace { previous: String, new: String },
    Delete(String),
    Verify(String),
}

impl PublicationRefEdit {
    /// Creates a ref only if it does not exist.
    pub fn create(name: impl Into<String>, oid: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            operation: RefOperation::Create(oid.into()),
        }
    }

    /// Replaces a ref only if it names the expected object.
    pub fn replace(
        name: impl Into<String>,
        previous: impl Into<String>,
        new: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            operation: RefOperation::Replace {
                previous: previous.into(),
                new: new.into(),
            },
        }
    }

    /// Deletes a ref only if it names the expected object.
    pub fn delete(name: impl Into<String>, previous: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            operation: RefOperation::Delete(previous.into()),
        }
    }

    /// Locks and verifies an existing ref without changing it.
    pub fn verify(name: impl Into<String>, previous: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            operation: RefOperation::Verify(previous.into()),
        }
    }

    fn write_command(
        &self,
        runner: &Runner,
        width: usize,
        commands: &mut String,
    ) -> io::Result<()> {
        let valid_oid = |oid: &String| is_oid(oid, width);
        if !is_shared_ref(&self.name)
            || !runner
                .run(&["check-ref-format", &self.name])?
                .status
                .success()
        {
            return Err(io::Error::other("invalid publication ref edit"));
        }
        let name = &self.name;
        let line = match &self.operation {
            RefOperation::Create(new) if valid_oid(new) => {
                writeln!(commands, "create {name} {new}")
            }
            RefOperation::Replace { previous, new } if valid_oid(previous) && valid_oid(new) => {
                writeln!(commands, "update {name} {new} {previous}")
            }
            RefOperation::Delete(old) if valid_oid(old) => {
                writeln!(commands, "delete {name} {old}")
            }
            RefOperation::Verify(old) if valid_oid(old) => {
                writeln!(commands, "verify {name} {old}")
            }
            _ => {
                return Err(io::Error::other(
                    "invalid object ID for publication ref edit",
                ));
            }
        };
        line.map_err(io::Error::other)
    }
}

/// Exclusive authority over one resource in a Git common directory.
///
/// The claim has no expiry. Dropping an unresolved guard leaves its claim in
/// place. Publication verifies the claim under Git's ref locks before dispatch.
pub struct PublicationGuard {
    runner: Runner,
    name: String,
    token: String,
}

impl PublicationGuard {
    /// Attempts to acquire a non-expiring claim without waiting for an owner.
    ///
    /// # Errors
    ///
    /// Returns contention, unsupported environment, or acquisition failure.
    pub fn acquire(repository: &Path, resource: &str) -> Result<Self, GuardAcquireError> {
        let (runner, name) = guard_repository(repository, resource)?;
        let mut entropy = vec![0_u8; 32];
        File::open("/dev/urandom")?.read_exact(&mut entropy)?;
        let token = git_text(runner.run_with_input(&["hash-object", "-w", "--stdin"], entropy)?)?;
        if !is_oid(&token, token.len()) || !matches!(token.len(), 40 | 64) {
            return Err(io::Error::other("Git returned an invalid guard token").into());
        }
        let create = format!("create {name} {token}\n");
        let attempt = runner.run_with_input(UPDATE_REF, create.into_bytes())?;
        if !attempt.status.success() {
            let current = runner.run(&["show-ref", "--verify", "--quiet", &name])?;
            if current.status.success() {
                return Err(GuardAcquireError::Contended);
            }
            return Err(git_failure(&attempt).into());
        }
        Ok(Self {
            runner,
            name,
            token,
        })
    }

    /// Runs caller validation under exclusion, then publishes the ref edits.
    ///
    /// Validation must only inspect authority and decide whether it still
    /// matches. An indeterminate outcome retains the claim.
    #[must_use]
    pub fn publish(
        self,
        edits: &[PublicationRefEdit],
        validate: impl FnOnce() -> bool,
    ) -> PublicationOutcome {
        self.publish_using(edits, validate, |runner| runner.command(UPDATE_REF))
    }

    fn publish_using(
        self,
        edits: &[PublicationRefEdit],
        validate: impl FnOnce() -> bool,
        command: impl FnOnce(&Runner) -> Command,
    ) -> PublicationOutcome {
        let outcome = self.publish_while_owned(edits, validate, command);
        if outcome != PublicationOutcome::Indeterminate {
            // Failure to clear the claim leaves future acquisitions refused.
            let _ = self.abort();
        }
        outcome
    }

    /// Releases this claim without publishing.
    ///
    /// # Errors
    ///
    /// Returns an error when Git cannot release the expected claim.
    pub fn abort(self) -> io::Result<()> {
        release(&self.runner, &self.name, &self.token)
    }

    fn publish_while_owned(
        &self,
        edits: &[PublicationRefEdit],
        validate: impl FnOnce() -> bool,
        command: impl FnOnce(&Runner) -> Command,
    ) -> PublicationOutcome {
        let mut commands = format!("start\nverify {} {}\n", self.name, self.token);
        for edit in edits {
            if edit
                .write_command(&self.runner, self.token.len(), &mut commands)
                .is_err()
            {
                return PublicationOutcome::NotCommitted;
            }
        }
        if !validate() {
            return PublicationOutcome::NotCommitted;
        }
        commands.push_str("prepare\n");
        run_publication(command(&self.runner), commands.as_bytes())
    }
}

/// An exact claim inspected for explicit operator recovery.
///
/// Recovery does not interpret age or process identity as authorization to
/// revoke. The operator must first reconcile the publication outcome at the
/// resource and coordinate with other users of that resource.
pub struct PublicationGuardRecovery {
    runner: Runner,
    name: String,
    token: String,
}

impl PublicationGuardRecovery {
    /// Reads the current claim without granting publication authority.
    ///
    /// # Errors
    ///
    /// Returns an error if the repository does not provide a trustworthy claim.
    pub fn inspect(repository: &Path, resource: &str) -> Result<Option<Self>, GuardAcquireError> {
        let (runner, name) = guard_repository(repository, resource)?;
        let listing = git_text(runner.run(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(symref)",
            &name,
        ])?)?;
        let fields = listing
            .lines()
            .filter_map(|line| line.split_once('\0'))
            .find_map(|(reference, rest)| (reference == name).then_some(rest));
        let Some(fields) = fields else {
            return Ok(None);
        };
        let (token, symbolic) = fields
            .split_once('\0')
            .ok_or_else(|| io::Error::other("invalid ref listing for publication claim"))?;
        if !symbolic.is_empty() || !matches!(token.len(), 40 | 64) || !is_oid(token, token.len()) {
            return Err(io::Error::other("invalid Git object ID for publication claim").into());
        }
        let token = token.to_owned();
        Ok(Some(Self {
            runner,
            name,
            token,
        }))
    }

    /// Revokes the inspected claim through an expected-value ref deletion.
    ///
    /// A publisher that reached prepare holds the claim's Git ref lock, so
    /// deletion cannot cross its commit. If deletion wins before prepare, the
    /// earlier publisher's claim verification must fail.
    ///
    /// # Errors
    ///
    /// Returns an error if a publisher holds the ref lock or the claim changed.
    pub fn revoke(self) -> io::Result<()> {
        release(&self.runner, &self.name, &self.token)
    }
}

fn guard_repository(
    repository: &Path,
    resource: &str,
) -> Result<(Runner, String), GuardAcquireError> {
    if resource.is_empty() || !cfg!(unix) {
        return Err(GuardAcquireError::Unsupported);
    }
    let environment: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let discovery = Runner::without_repository(&environment).in_directory(repository);
    let common = discovery.run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    if !common.status.success() {
        return Err(GuardAcquireError::Unsupported);
    }
    let path = git_text(common)?;
    if !Path::new(&path).is_absolute() {
        return Err(GuardAcquireError::Unsupported);
    }
    let common = canonicalize(path)?;
    let runner = Runner::new(&common, &environment);
    let backend = runner.run(&["config", "--local", "--get", "extensions.refStorage"])?;
    match backend.status.code() {
        Some(1) => {}
        Some(0) if git_text(backend)? == "files" => {}
        _ => return Err(GuardAcquireError::Unsupported),
    }
    let key = git_text(
        runner.run_with_input(&["hash-object", "--stdin"], resource.as_bytes().to_vec())?,
    )?;
    if !matches!(key.len(), 40 | 64) || !is_oid(&key, key.len()) {
        return Err(io::Error::other("Git returned an invalid resource digest").into());
    }
    Ok((runner, format!("{GUARD_PREFIX}{key}")))
}

fn is_shared_ref(name: &str) -> bool {
    let Some(path) = name.strip_prefix("refs/") else {
        return false;
    };
    let namespace = path.split_once('/').map_or(path, |(first, _)| first);
    !NON_SHARED_NAMESPACES
        .iter()
        .any(|private| namespace.eq_ignore_ascii_case(private))
}

fn is_oid(oid: &str, width: usize) -> bool {
    oid.len() == width
        && oid
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        && oid.bytes().any(|byte| byte != b'0')
}

fn release(runner: &Runner, name: &str, token: &str) -> io::Result<()> {
    let command = format!("delete {name} {token}\n");
    git_text(runner.run_with_input(UPDATE_REF, command.into_bytes())?).map(|_| ())
}

fn git_text(output: Output) -> io::Result<String> {
    if !output.status.success() {
        return Err(git_failure(&output));
    }
    String::from_utf8(output.stdout)
        .map(|mut text| {
            if text.ends_with('\n') {
                text.pop();
            }
            text
        })
        .map_err(io::Error::other)
}

fn git_failure(output: &Output) -> io::Error {
    io::Error::other(String::from_utf8_lossy(&output.stderr).into_owned())
}

fn run_publication(mut command: Command, commands: &[u8]) -> PublicationOutcome {
    let Ok(mut child) = command.stdin(Stdio::piped()).stderr(Stdio::null()).spawn() else {
        return PublicationOutcome::NotCommitted;
    };
    let mut dispatched = false;
    let acknowledged = (|| -> io::Result<bool> {
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("missing Git stdin"))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing Git stdout"))?;
        let mut output = BufReader::new(output);
        input.write_all(commands)?;
        if !acknowledgement(&mut output, "start: ok\n")
            || !acknowledgement(&mut output, "prepare: ok\n")
        {
            return Ok(false);
        }
        dispatched = true;
        input.write_all(b"commit\n")?;
        drop(input);
        Ok(acknowledgement(&mut output, "commit: ok\n"))
    })()
    .unwrap_or(false);
    let finished = child.wait().is_ok_and(|status| status.success());
    match (dispatched, acknowledged && finished) {
        (true, true) => PublicationOutcome::Committed,
        (true, false) => PublicationOutcome::Indeterminate,
        (false, _) => PublicationOutcome::NotCommitted,
    }
}

fn acknowledgement(reader: &mut impl BufRead, expected: &str) -> bool {
    let mut line = String::new();
    reader.read_line(&mut line).is_ok() && line == expected
}

#[cfg(test)]
#[path = "publication_guard_tests.rs"]
mod tests;
