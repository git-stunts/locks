//! Store selection, initialization and validation, as `resolve_store`,
//! `create_store` and `validate_store` in `lib/040-the-store.sh` do them.
//!
//! Subject discovery and the `locks.store` read run Git with the caller's
//! environment and `LC_ALL=C`, as the Bash reference does; `git init` and validation run
//! through the isolated store plumbing of [`crate::git::Runner`]. The other
//! steps of `create_store` (`mkdir -p`, `mktemp -d`, `mv -n`, `rm -rf`) run as
//! the same commands, so their outcomes and diagnostics are the reference's.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::Store;
use crate::git::Runner;

/// The selector that chose a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreSource {
    /// A nonempty `GIT_LOCKS_STORE`.
    Env,
    /// A nonempty `locks.store` from the caller's Git configuration.
    Config,
    /// The per-user default under `GIT_LOCKS_HOME` or `$HOME/.git-stunts`.
    Default,
}

impl StoreSource {
    /// The `source` value of the `store` line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Config => "config",
            Self::Default => "default",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct DirectoryIdentity {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl DirectoryIdentity {
    fn read(path: &Path) -> Result<Self, SelectError> {
        let path = fs::canonicalize(path)
            .map_err(|error| read(format!("cannot resolve the store directory: {error}")))?;
        let metadata = fs::metadata(&path)
            .map_err(|error| read(format!("cannot inspect the store directory: {error}")))?;
        Ok(Self {
            path,
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

/// A selected, existing and valid store.
///
/// ```compile_fail,E0616
/// use git_locks_core::SelectedStore;
/// use std::path::PathBuf;
///
/// fn retarget(store: &mut SelectedStore) {
///     store.path = PathBuf::from("/different.git");
/// }
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct SelectedStore {
    path: PathBuf,
    source: StoreSource,
    self_directory: Option<DirectoryIdentity>,
    environment: Vec<(OsString, OsString)>,
}

impl fmt::Debug for SelectedStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectedStore")
            .field("path", &self.path)
            .field("source", &self.source)
            .field("is_self", &self.is_self())
            .finish_non_exhaustive()
    }
}

impl SelectedStore {
    /// The store's absolute path, valid UTF-8, without trailing slashes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Take the selected path for operations that perform their own reads.
    #[must_use]
    pub fn into_path(self) -> PathBuf {
        self.path
    }

    /// The selector that chose the store.
    #[must_use]
    pub const fn source(&self) -> StoreSource {
        self.source
    }

    /// Whether `path`, after trailing slashes are removed, is the same text as
    /// the subject's common Git directory that Git reports, the comparison
    /// `validate_store` makes. An alias such as `subject.git/.` or a symlink is
    /// not `self`.
    #[must_use]
    pub const fn is_self(&self) -> bool {
        self.self_directory.is_some()
    }

    /// Open the selected path with the same environment that validated it.
    /// Reads start at the state refs. A store that subsequently disappears
    /// still reports `store-read` when Git cannot enumerate the refs.
    #[must_use]
    pub fn into_store(self) -> Store {
        Store {
            git_dir: self.path,
            environment: self.environment,
            read_budget: None,
            selected: true,
        }
    }

    /// Validate the physical path used by offline recovery under the original
    /// selection environment, including when the selected spelling matches.
    ///
    /// # Errors
    ///
    /// Returns an error if `physical` is relative or fails validation under
    /// the original selection policy.
    pub fn into_recovery_store(mut self, physical: &Path) -> Result<Store, SelectError> {
        if !physical.is_absolute() {
            return Err(read("the physical store path must be absolute"));
        }
        let is_self = match &self.self_directory {
            Some(subject) => *subject == DirectoryIdentity::read(physical)?,
            None => false,
        };
        validate(physical, is_self, &self.environment)?;
        self.path = physical.to_path_buf();
        Ok(self.into_store())
    }
}

/// Why no store was selected. Each detail is the Bash reference's text, as
/// bytes because it may quote a path or Git output that is not UTF-8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectError {
    /// The selection is invalid input: `self` outside a repository, or a store
    /// path that is not UTF-8 (reason `usage`, exit 2).
    Usage(Vec<u8>),
    /// The subject, the selector or the selected path cannot be read or is not
    /// a valid store (reason `store-read`, exit 2).
    Read(Vec<u8>),
    /// A missing store could not be created (reason `store-write`, exit 2).
    Write(Vec<u8>),
}

impl SelectError {
    /// The public error reason.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::Read(_) => "store-read",
            Self::Write(_) => "store-write",
        }
    }

    /// The detail, as bytes.
    #[must_use]
    pub fn detail(&self) -> &[u8] {
        match self {
            Self::Usage(detail) | Self::Read(detail) | Self::Write(detail) => detail,
        }
    }
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}",
            self.reason(),
            String::from_utf8_lossy(self.detail())
        )
    }
}

impl std::error::Error for SelectError {}

fn read(detail: impl Into<Vec<u8>>) -> SelectError {
    SelectError::Read(detail.into())
}

fn write(detail: impl Into<Vec<u8>>) -> SelectError {
    SelectError::Write(detail.into())
}

fn joined(prefix: &str, rest: &[u8]) -> Vec<u8> {
    let mut out = prefix.as_bytes().to_vec();
    out.extend_from_slice(rest);
    out
}

/// The last value of `name` in `environment`, as a process would see it.
fn lookup<'a>(environment: &'a [(OsString, OsString)], name: &str) -> Option<&'a OsStr> {
    environment
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_os_str())
}

fn nonempty<'a>(environment: &'a [(OsString, OsString)], name: &str) -> Option<&'a [u8]> {
    lookup(environment, name)
        .map(OsStrExt::as_bytes)
        .filter(|value| !value.is_empty())
}

/// stdout then stderr, as `2>&1` collects them.
fn combined(output: &Output) -> Vec<u8> {
    let mut said = output.stdout.clone();
    said.extend_from_slice(&output.stderr);
    said
}

/// Without every trailing newline, as a command substitution strips them.
fn substituted(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|&byte| byte != b'\n')
        .map_or(0, |at| at + 1);
    &bytes[..end]
}

/// Without one trailing newline, as `${value%$'\n'}` strips it.
fn one_newline(bytes: &[u8]) -> &[u8] {
    bytes.strip_suffix(b"\n").unwrap_or(bytes)
}

/// Run a command as `bin/git-locks` runs it: the caller's environment, in
/// `cwd`, with `LC_ALL=C` (`lib/000-prelude.sh` exports it for the whole
/// script), so Git's and the tools' diagnostics are untranslated and
/// `outside_repository` can recognize Git's ordinary absence.
fn caller<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> io::Result<Output> {
    caller_command(program, args, environment, cwd).output()
}

fn caller_command<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(
            environment
                .iter()
                .filter(|(name, _)| name != "LC_ALL")
                .map(|(name, value)| (name, value)),
        )
        .env("LC_ALL", "C")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null());
    command
}

fn present(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

const OUTSIDE: &[u8] = b"fatal: not a git repository (or any of the parent directories): .git";
const MOUNT_PREFIX: &[u8] = b"fatal: not a git repository (or any parent up to mount point ";
const MOUNT_SUFFIX: &[u8] =
    b"\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).";

/// Accept only Git's ordinary absence, never a failed repository discovery,
/// and never beside repository metadata that Git may have failed to read.
fn outside_repository(environment: &[(OsString, OsString)], said: &[u8], cwd: &Path) -> bool {
    if ["GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE"]
        .iter()
        .any(|name| lookup(environment, name).is_some())
    {
        return false;
    }
    let mount = said.len() >= MOUNT_PREFIX.len() + MOUNT_SUFFIX.len()
        && said.starts_with(MOUNT_PREFIX)
        && said.ends_with(MOUNT_SUFFIX);
    if said != OUTSIDE && !mount {
        return false;
    }
    if cwd.as_os_str().as_bytes().contains(&b'\n') {
        return false;
    }
    let mut dir = Some(cwd);
    while let Some(current) = dir {
        if present(&current.join(".git")) {
            return false;
        }
        if present(&current.join("HEAD"))
            && ["objects", "refs", "config"]
                .iter()
                .any(|name| fs::metadata(current.join(name)).is_ok())
        {
            return false;
        }
        dir = current.parent();
    }
    true
}

fn path_of(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

/// Select the store for a caller in `cwd` with `environment`, create it when
/// it is missing, and validate it, as `resolve_store` does without `--no-init`.
///
/// # Errors
///
/// Returns a [`SelectError`] with the Bash reference's reason when the subject
/// or selector cannot be read, the selection is invalid, the store cannot be
/// created, or the selected path is not a valid store.
pub fn select_store(
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<SelectedStore, SelectError> {
    select_store_with_bootstrap(environment, cwd, &Uninterrupted)
}

/// Controls cancellation while preparing a missing store.
pub trait BootstrapControl {
    /// Start monitoring a missing store's initialization.
    ///
    /// # Errors
    /// Returns an I/O error if initialization cannot be monitored.
    fn begin(&self) -> io::Result<()> {
        Ok(())
    }

    /// Stop before the next initialization step.
    fn interrupted(&self) -> bool;

    /// Run Git initialization or the pending publication.
    ///
    /// # Errors
    /// Returns an I/O error if the process could not run or was interrupted.
    fn run_step(&self, command: &mut Command) -> io::Result<Output>;
}

struct Uninterrupted;

impl BootstrapControl for Uninterrupted {
    fn interrupted(&self) -> bool {
        false
    }

    fn run_step(&self, command: &mut Command) -> io::Result<Output> {
        command.output()
    }
}

/// Select a store, using `bootstrap` if a private initialization is needed.
///
/// # Errors
/// Returns the same errors as [`select_store`], including a write error for
/// interrupted initialization.
pub fn select_store_with_bootstrap(
    environment: &[(OsString, OsString)],
    cwd: &Path,
    bootstrap: &dyn BootstrapControl,
) -> Result<SelectedStore, SelectError> {
    match select(environment, cwd, Some(bootstrap))? {
        Selection::Store(store) => Ok(store),
        // A selection that may create the store never reports it missing.
        Selection::Missing(path) => Err(read(joined(
            "not a Git lock store: ",
            path.as_os_str().as_bytes(),
        ))),
    }
}

/// What a selection that never creates a store finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// A selected, existing and valid store.
    Store(SelectedStore),
    /// Nothing exists at the selected path, not even a dangling link: the
    /// caller reports it as `store_missing` does.
    Missing(PathBuf),
}

/// Select the caller's store as `resolve_store` does with `--no-init`, the
/// selection of `gc` and `recover`: a missing store is reported, never
/// created; an existing one is validated.
///
/// # Errors
///
/// Returns a [`SelectError`] as [`select_store`] does, except that nothing
/// is created.
pub fn select_existing_store(
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Selection, SelectError> {
    select(environment, cwd, None)
}

fn select(
    environment: &[(OsString, OsString)],
    cwd: &Path,
    bootstrap: Option<&dyn BootstrapControl>,
) -> Result<Selection, SelectError> {
    let absolute_cwd = std::path::absolute(cwd)
        .map_err(|error| read(format!("cannot resolve the working directory: {error}")))?;
    let cwd = absolute_cwd.as_path();
    let discovery = caller(
        "git",
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        environment,
        cwd,
    )
    .map_err(|error| read(format!("cannot discover the subject repository: {error}")))?;
    let said = combined(&discovery);
    let common: Option<Vec<u8>> = if discovery.status.success() {
        let common = one_newline(&said);
        if !common.starts_with(b"/") || common.contains(&b'\n') {
            return Err(read("invalid subject repository path"));
        }
        Some(common.to_vec())
    } else {
        let said = substituted(&said);
        if discovery.status.code() != Some(128) || !outside_repository(environment, said, cwd) {
            return Err(read(joined(
                "cannot discover the subject repository: ",
                said,
            )));
        }
        None
    };
    let (selector, mut source) = if let Some(selector) = nonempty(environment, "GIT_LOCKS_STORE") {
        (selector.to_vec(), StoreSource::Env)
    } else {
        let config = caller("git", &["config", "--get", "locks.store"], environment, cwd)
            .map_err(|error| read(format!("cannot read locks.store: {error}")))?;
        let said = combined(&config);
        let selector = match config.status.code() {
            Some(0) => one_newline(&said).to_vec(),
            Some(1) if substituted(&said).is_empty() => Vec::new(),
            _ => {
                return Err(read(joined(
                    "cannot read locks.store: ",
                    substituted(&said),
                )));
            }
        };
        (selector, StoreSource::Config)
    };
    if selector.contains(&b'\n') {
        return Err(read("the store selector must not contain a newline"));
    }
    let key: Vec<u8> = match &common {
        Some(common) => common.strip_suffix(b"/.git").unwrap_or(common).to_vec(),
        None => cwd.as_os_str().as_bytes().to_vec(),
    };
    let mut store: Vec<u8> = if selector.is_empty() {
        source = StoreSource::Default;
        let mut home = if let Some(home) = nonempty(environment, "GIT_LOCKS_HOME") {
            home.to_vec()
        } else if let Some(home) = nonempty(environment, "HOME") {
            [home, b"/.git-stunts"].concat()
        } else {
            return Err(read(
                "default store requires HOME or GIT_LOCKS_HOME; alternatively select a store with GIT_LOCKS_STORE or locks.store",
            ));
        };
        if !home.starts_with(b"/") {
            home = [&key[..], b"/", &home].concat();
        }
        [&home[..], b"/locks", &key].concat()
    } else if selector == b"self" {
        common.clone().ok_or_else(|| {
            SelectError::Usage(
                b"GIT_LOCKS_STORE=self needs a git repository; this directory is not in one"
                    .to_vec(),
            )
        })?
    } else if selector.starts_with(b"/") {
        selector
    } else {
        [&key[..], b"/", &selector].concat()
    };
    if store.contains(&b'\n') {
        return Err(read("the store path must not contain a newline"));
    }
    if std::str::from_utf8(&store).is_err() {
        return Err(SelectError::Usage(
            b"the store path must be valid UTF-8".to_vec(),
        ));
    }
    while store.len() > 1 && store.ends_with(b"/") {
        store.pop();
    }
    let is_self = common.as_deref() == Some(&store[..]);
    existing(path_of(store), source, is_self, bootstrap, environment, cwd)
}

/// Validate the selected path and create it if missing when a bootstrap
/// controller is supplied.
fn existing(
    path: PathBuf,
    source: StoreSource,
    is_self: bool,
    bootstrap: Option<&dyn BootstrapControl>,
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Selection, SelectError> {
    if !present(&path) {
        let Some(bootstrap) = bootstrap else {
            return Ok(Selection::Missing(path));
        };
        create(&path, environment, cwd, bootstrap)?;
    }
    let self_directory = if is_self {
        Some(DirectoryIdentity::read(&path)?)
    } else {
        None
    };
    validate(&path, is_self, environment)?;
    Ok(Selection::Store(SelectedStore {
        path,
        source,
        self_directory,
        environment: environment.to_vec(),
    }))
}

/// Complete a short filesystem step outside the caller's process group. On
/// cancellation, allocation still reports the private path and removal of
/// an owned preparation can finish.
fn step(
    program: &str,
    args: &[&OsStr],
    what: &str,
    environment: &[(OsString, OsString)],
    cwd: &Path,
) -> Result<Vec<u8>, SelectError> {
    step_output(
        caller_command(program, args, environment, cwd)
            .process_group(0)
            .output(),
        what,
    )
}

fn step_output(output: io::Result<Output>, what: &str) -> Result<Vec<u8>, SelectError> {
    let output = output.map_err(|error| write(format!("{what}: {error}")))?;
    let said = substituted(&combined(&output)).to_vec();
    if output.status.success() {
        Ok(said)
    } else {
        Err(write(joined(&format!("{what}: "), &said)))
    }
}

/// Removes the private initialization directory on return or unwind,
/// including when the caller handles INT or TERM and interrupts initialization.
struct Prepared(PathBuf);

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Initialize privately, then publish a complete store with `mv -n`.
fn create(
    store: &Path,
    environment: &[(OsString, OsString)],
    cwd: &Path,
    bootstrap: &dyn BootstrapControl,
) -> Result<(), SelectError> {
    bootstrap
        .begin()
        .map_err(|error| write(format!("cannot monitor lock store initialization: {error}")))?;
    let checkpoint = || {
        if bootstrap.interrupted() {
            Err(write("lock store initialization interrupted"))
        } else {
            Ok(())
        }
    };
    checkpoint()?;
    let bytes = store.as_os_str().as_bytes();
    // `${STORE%/*}`: everything before the last slash, empty for `/name`.
    let parent = OsStr::from_bytes(&bytes[..bytes.iter().rposition(|&b| b == b'/').unwrap_or(0)]);
    step(
        "mkdir",
        &[OsStr::new("-p"), OsStr::new("--"), parent],
        "cannot create the lock store parent",
        environment,
        cwd,
    )?;
    let mut template = parent.to_os_string();
    template.push("/.git-locks.init.XXXXXXXX");
    checkpoint()?;
    let prepared = step(
        "mktemp",
        &[OsStr::new("-d"), &template],
        "cannot prepare the lock store",
        environment,
        cwd,
    )?;
    let prepared = Prepared(path_of(prepared));
    checkpoint()?;
    let init = bootstrap
        .run_step(&mut Runner::without_repository(environment).command(&[
            OsStr::new("init"),
            OsStr::new("-q"),
            OsStr::new("--bare"),
            OsStr::new("--object-format=sha1"),
            OsStr::new("--template="),
            prepared.0.as_os_str(),
        ]))
        .map_err(|error| write(format!("cannot initialize the lock store: {error}")))?;
    checkpoint()?;
    if !init.status.success() {
        return Err(write(joined(
            "cannot initialize the lock store: ",
            substituted(&combined(&init)),
        )));
    }
    // Another initializer may already have published while Git was preparing ours.
    if present(store) {
        return Ok(());
    }
    // If another initializer wins between the check and the rename, `mv -n`
    // may place our directory INSIDE its completed store. Remove only that
    // owned directory; the caller then validates the winning store.
    checkpoint()?;
    let mut publish = caller_command(
        "mv",
        &[
            OsStr::new("-n"),
            OsStr::new("--"),
            prepared.0.as_os_str(),
            store.as_os_str(),
        ],
        environment,
        cwd,
    );
    let publication = step_output(
        bootstrap.run_step(&mut publish),
        "cannot publish the lock store",
    );
    let nested = store.join(prepared.0.file_name().unwrap_or_default());
    if !prepared.0.exists() && nested.is_dir() {
        step(
            "rm",
            &[OsStr::new("-rf"), OsStr::new("--"), nested.as_os_str()],
            "cannot remove the unused initialization directory",
            environment,
            cwd,
        )?;
    }
    publication?;
    checkpoint()
}

/// Refuse anything but an existing bare repository, or the subject's own Git
/// directory.
fn validate(
    store: &Path,
    is_self: bool,
    environment: &[(OsString, OsString)],
) -> Result<(), SelectError> {
    let shown = store.as_os_str().as_bytes();
    if !(store.is_dir() && store.join("HEAD").is_file() && store.join("objects").is_dir()) {
        return Err(read(
            [
                b"not a Git lock store: ",
                shown,
                b"; choose a missing path or an existing bare repository",
            ]
            .concat(),
        ));
    }
    let open = |rest: &[u8]| read([b"cannot open the lock store at ", shown, b": ", rest].concat());
    let bare = Runner::new(store, environment)
        .run(&["rev-parse", "--is-bare-repository"])
        .map_err(|error| open(error.to_string().as_bytes()))?;
    let said = combined(&bare);
    if !bare.status.success() {
        return Err(open(substituted(&said)));
    }
    if is_self || substituted(&said) == b"true" {
        Ok(())
    } else {
        Err(read(
            "the lock store must be bare; use self to share the subject repository",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{one_newline, outside_repository, substituted};
    use std::ffi::OsString;
    use std::path::Path;

    #[test]
    fn command_substitution_strips_every_trailing_newline() {
        assert_eq!(substituted(b"a\n\n"), b"a");
        assert_eq!(substituted(b"\n\n"), b"");
        assert_eq!(substituted(b"a\nb"), b"a\nb");
        assert_eq!(one_newline(b"a\n\n"), b"a\n");
        assert_eq!(one_newline(b"a"), b"a");
    }

    #[test]
    fn only_ordinary_absence_is_outside_a_repository() {
        let none: Vec<(OsString, OsString)> = Vec::new();
        let root = Path::new("/");
        let plain = b"fatal: not a git repository (or any of the parent directories): .git";
        assert!(outside_repository(&none, plain, root));
        let mount = b"fatal: not a git repository (or any parent up to mount point /x)\nStopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).";
        assert!(outside_repository(&none, mount, root));
        assert!(!outside_repository(
            &none,
            b"fatal: injected discovery failure",
            root
        ));
        let with_git_dir = vec![(OsString::from("GIT_DIR"), OsString::new())];
        assert!(!outside_repository(&with_git_dir, plain, root));
    }
}
