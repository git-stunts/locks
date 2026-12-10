//! Publication through the Git CLI: record blobs, a successor tree built from
//! the observed root in a private index, and one expected-old-root
//! `update-ref --no-deref --stdin` transaction.
//!
//! Mirrors `write_blob` in `lib/050-the-snapshot.sh`, `state_tree` in
//! `lib/045-state-tree.sh`, and `transact` with `publication_conflict` and
//! `publication_lock_busy` in `lib/060-the-transition-plan.sh`, and steps 4 to
//! 6 of `docs/state-protocol.md`. Only a root comparison Git refuses asks the
//! caller to replan; a busy ref lock retries the same candidate; anything else
//! is a `store-write` failure, and a transaction killed at the caller's
//! deadline has an unknown outcome.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use crate::git::{Bounded, Capture, Runner, UPDATE_REF};
use crate::read::valid_name;
use crate::retry::{Backoff, Clock, Random, RetryPolicy, SplitMix64, SystemClock};
use crate::{STATE_REF, Store};

/// One change to an entry of the state tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Set the entry at `path` to the ordinary (`100644`) blob `blob`.
    Put {
        /// The entry path relative to the root.
        path: String,
        /// The blob's lowercase hexadecimal object ID.
        blob: String,
    },
    /// Remove the entry at `path`; removing an absent entry changes nothing.
    Delete {
        /// The entry path relative to the root.
        path: String,
    },
}

/// The outcome of one publication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Publication {
    /// `refs/locks/state` now holds this root, which may equal the expected one.
    Published(String),
    /// The root was not the expected one, so nothing moved; the caller re-reads
    /// and replans. Git's message is kept.
    RootMismatch(String),
    /// The ref lock stayed held through every retry of the same candidate. The
    /// lock file is left in place. A `store-write` failure.
    LockBusy(String),
    /// Nothing was published, for the reason given: Git could not run, an
    /// input was invalid, the store refused a write, or the deadline passed
    /// before the transaction started. A `store-write` failure.
    Failed(String),
    /// The transaction was killed at the caller's deadline or its budget
    /// ([`GitCli::with_budget`]), or talking to it
    /// failed, after it started: the new root may or may not be published.
    /// The kill is `SIGKILL`, so a `refs/locks/state.lock` that `update-ref`
    /// held may remain, and later publications report [`Self::LockBusy`]
    /// until it is recovered; this backend never removes it.
    Uncertain(String),
}

impl Publication {
    /// The public error reason of an unsuccessful publication that is not a
    /// root mismatch: always `store-write`.
    #[must_use]
    pub const fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Published(_) | Self::RootMismatch(_) => None,
            Self::LockBusy(_) | Self::Failed(_) | Self::Uncertain(_) => Some("store-write"),
        }
    }
}

/// Why offline migration did not report a published root
/// ([`GitCli::migrate`]). Each maps to the `store-write` reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Migration {
    /// The migrated root could not be built; no ref moved. Git's message is
    /// kept.
    Tree(String),
    /// The transaction that creates the root and deletes the legacy refs
    /// could not start or failed with Git's message; no ref moved.
    Transaction(String),
    /// After Git started, contact was lost or the process terminated without
    /// a conclusive result. The transaction may have committed.
    Uncertain(String),
}

/// Why a blob could not be written. Maps to the `store-write` reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteError(
    /// What failed, with Git's message when it gave one.
    pub String,
);

impl WriteError {
    /// The public error reason: always `store-write`.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        "store-write"
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not write the record: {}", self.0)
    }
}

impl std::error::Error for WriteError {}

/// The object and ref operations publication needs.
pub trait Backend {
    /// Write `bytes` as a blob and return its object ID. An unpublished blob
    /// grants nothing.
    ///
    /// # Errors
    ///
    /// Returns a [`WriteError`] when Git cannot write the object, or when
    /// the clock reaches `deadline` first.
    fn write_blob(&self, bytes: &[u8], deadline: Option<Instant>) -> Result<String, WriteError>;

    /// Publish the tree `expected` with `edits` applied, only while
    /// `refs/locks/state` holds `expected` (`None`: no root exists). Every Git
    /// invocation is killed when the clock reaches `deadline`.
    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        deadline: Option<Instant>,
    ) -> Publication;
}

/// Observe whether a publication had an unknown outcome while delegating all
/// writes to the underlying backend.
pub struct PublicationWatch<'b> {
    backend: &'b dyn Backend,
    uncertain: Cell<bool>,
}

impl<'b> PublicationWatch<'b> {
    /// Create a watch for an operation whose backend outcomes matter.
    pub const fn new(backend: &'b dyn Backend) -> Self {
        Self {
            backend,
            uncertain: Cell::new(false),
        }
    }

    /// Whether the watched backend returned [`Publication::Uncertain`].
    #[must_use]
    pub fn was_uncertain(&self) -> bool {
        self.uncertain.get()
    }
}

impl Backend for PublicationWatch<'_> {
    fn write_blob(&self, bytes: &[u8], deadline: Option<Instant>) -> Result<String, WriteError> {
        self.backend.write_blob(bytes, deadline)
    }

    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        deadline: Option<Instant>,
    ) -> Publication {
        let publication = self.backend.publish(expected, edits, deadline);
        if matches!(publication, Publication::Uncertain(_)) {
            self.uncertain.set(true);
        }
        publication
    }
}

/// The Git CLI backend for one store.
pub struct GitCli {
    git: Runner,
    temp: PathBuf,
    clock: Arc<dyn Clock>,
    lock_retry: RetryPolicy,
    offline_publication: bool,
    budget: Option<Duration>,
    seeds: Mutex<SplitMix64>,
    /// The object ID length of the store's object format, once Git has
    /// named it: one `rev-parse --show-object-format` per backend.
    width: OnceLock<usize>,
    /// The blobs [`Backend::write_blob`] wrote: `hash-object -w` made each an
    /// existing blob, so publication need not ask `cat-file` about it again.
    written: Mutex<BTreeSet<String>>,
}

/// The Git budget of every admission, verification, renewal and cleanup call
/// (git-stunts/locks#138): 10 seconds.
pub const GIT_BUDGET: Duration = Duration::from_secs(10);

/// What ended a killed Git call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Killed {
    /// The caller's deadline.
    Deadline,
    /// The call's own budget.
    Budget,
}

impl fmt::Debug for GitCli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitCli")
            .field("temp", &self.temp)
            .field("lock_retry", &self.lock_retry)
            .field("offline_publication", &self.offline_publication)
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

impl GitCli {
    /// The backend for `store`, with the system clock, entropy-seeded jitter,
    /// [`RetryPolicy::LOCK_BUSY`] and no per-call budget. Private indexes go
    /// under the store environment's `TMPDIR`, or the system temporary
    /// directory.
    #[must_use]
    pub fn new(store: &Store) -> Self {
        Self {
            git: Runner::new(&store.git_dir, &store.environment),
            temp: temp_dir(store),
            clock: Arc::new(SystemClock),
            lock_retry: RetryPolicy::LOCK_BUSY,
            offline_publication: false,
            budget: None,
            seeds: Mutex::new(SplitMix64::from_entropy()),
            width: OnceLock::new(),
            written: Mutex::new(BTreeSet::new()),
        }
    }

    /// Publish during offline maintenance. A held lock stops the command
    /// immediately and errors contain Git's combined transaction output.
    #[must_use]
    pub fn for_offline_maintenance(store: &Store) -> Self {
        Self {
            offline_publication: true,
            lock_retry: RetryPolicy {
                attempts: 1,
                ..RetryPolicy::LOCK_BUSY
            },
            ..Self::new(store)
        }
    }

    /// Measure deadlines and pause on `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Retry a busy ref lock under `policy`.
    #[must_use]
    pub const fn with_lock_retry(mut self, policy: RetryPolicy) -> Self {
        self.lock_retry = policy;
        self
    }

    /// Draw jitter from a generator seeded with `seed`.
    #[must_use]
    pub fn with_seed(self, seed: u64) -> Self {
        Self {
            seeds: Mutex::new(SplitMix64::new(seed)),
            ..self
        }
    }

    /// Give every Git call this backend runs at most `budget` on its clock,
    /// as admission does (git-stunts/locks#138). A call past its budget is
    /// killed and reported as having exceeded it.
    #[must_use]
    pub const fn with_budget(mut self, budget: Duration) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Run one Git call until it ends, the caller's `deadline` passes or its
    /// budget runs out, whichever is first. A kill reports `Deadline`, with
    /// [`Killed::Budget`] when the budget, not the deadline, ended it.
    fn run(
        &self,
        args: &[&str],
        env: &[(&str, &OsStr)],
        input: &[u8],
        deadline: Option<Instant>,
    ) -> Result<Output, (Bounded, Killed)> {
        self.run_capture(args, env, input, deadline, Capture::Separate)
    }

    fn run_capture(
        &self,
        args: &[&str],
        env: &[(&str, &OsStr)],
        input: &[u8],
        deadline: Option<Instant>,
        capture: Capture,
    ) -> Result<Output, (Bounded, Killed)> {
        let budget = self
            .budget
            .and_then(|budget| self.clock.now().checked_add(budget));
        let (bound, killed) = match (deadline, budget) {
            (Some(deadline), Some(budget)) if budget < deadline => (Some(budget), Killed::Budget),
            (None, Some(budget)) => (Some(budget), Killed::Budget),
            (deadline, _) => (deadline, Killed::Deadline),
        };
        let bound = bound.map(|bound| (bound, &*self.clock));
        self.git
            .run_bounded(args, env, input, bound, capture)
            .map_err(|error| (error, killed))
    }

    fn run_transaction(
        &self,
        input: &[u8],
        deadline: Option<Instant>,
        capture: Capture,
    ) -> Result<Output, (Bounded, Killed)> {
        self.run_capture(UPDATE_REF, &[], input, deadline, capture)
    }

    /// What a budget kill reports.
    fn budget_words(&self) -> String {
        format!(
            "the Git call exceeded its {}-second budget and was terminated",
            self.budget.unwrap_or_default().as_secs()
        )
    }

    /// A step before the transaction: every failure publishes nothing.
    fn step(
        &self,
        what: &str,
        args: &[&str],
        env: &[(&str, &OsStr)],
        input: &[u8],
        deadline: Option<Instant>,
    ) -> Result<String, String> {
        let output = self
            .run(args, env, input, deadline)
            .map_err(|error| match error {
                (Bounded::Spawn(error) | Bounded::Io(error), _) => {
                    format!("cannot run git {what}: {error}")
                }
                (Bounded::Deadline, Killed::Deadline) => {
                    format!("git {what} timed out at the deadline")
                }
                (Bounded::Deadline, Killed::Budget) => {
                    format!("git {what}: {}", self.budget_words())
                }
            })?;
        if !output.status.success() {
            return Err(format!("git {what} failed: {}", text(&output.stderr)));
        }
        Ok(text(&output.stdout))
    }

    /// The object ID length of the store's object format, asked of Git once
    /// per backend: a repository's object format does not change under it.
    fn width(&self, deadline: Option<Instant>) -> Result<usize, String> {
        if let Some(width) = self.width.get() {
            return Ok(*width);
        }
        let width = self.object_format(deadline)?;
        Ok(*self.width.get_or_init(|| width))
    }

    fn object_format(&self, deadline: Option<Instant>) -> Result<usize, String> {
        match self
            .step(
                "rev-parse",
                &["rev-parse", "--show-object-format"],
                &[],
                &[],
                deadline,
            )?
            .as_str()
        {
            "sha1" => Ok(40),
            "sha256" => Ok(64),
            other => Err(format!("unsupported object format {other}")),
        }
    }

    /// Build the successor tree in a private index, removed on every path.
    fn successor(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        width: usize,
        deadline: Option<Instant>,
    ) -> Result<String, String> {
        let index = PrivateIndex::create(&self.temp)?;
        let file = index.0.join("index");
        let env: [(&str, &OsStr); 1] = [("GIT_INDEX_FILE", file.as_os_str())];
        let base = expected.unwrap_or("--empty");
        self.step("read-tree", &["read-tree", base], &env, &[], deadline)?;
        let zero = "0".repeat(width);
        let info: String = edits
            .iter()
            .map(|edit| match edit {
                Edit::Put { path, blob } => format!("100644 {blob}\t{path}\n"),
                Edit::Delete { path } => format!("0 {zero}\t{path}\n"),
            })
            .collect();
        self.step(
            "update-index",
            &["update-index", "--index-info"],
            &env,
            info.as_bytes(),
            deadline,
        )?;
        let next = self.step("write-tree", &["write-tree"], &env, &[], deadline)?;
        if !oid_of_width(&next, width) {
            return Err(format!("invalid successor state object id {next}"));
        }
        Ok(next)
    }

    /// Every object an edit puts must be an existing blob: a tree or commit ID
    /// would build a root that every reader refuses. A blob this backend
    /// wrote is one already; one `cat-file` checks the others.
    fn blobs_exist(&self, edits: &[Edit], deadline: Option<Instant>) -> Result<(), String> {
        let written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        let blobs: Vec<&str> = edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Put { blob, .. } if !written.contains(blob) => Some(blob.as_str()),
                Edit::Put { .. } | Edit::Delete { .. } => None,
            })
            .collect();
        drop(written);
        if blobs.is_empty() {
            return Ok(());
        }
        let mut input = blobs.join("\n");
        input.push('\n');
        let report = self.step(
            "cat-file",
            &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
            &[],
            input.as_bytes(),
            deadline,
        )?;
        let rows: Vec<&str> = report.lines().collect();
        if rows.len() != blobs.len() {
            return Err(format!(
                "cat-file --batch-check output does not parse: {report}"
            ));
        }
        for (blob, row) in blobs.iter().zip(rows) {
            if row != format!("{blob} blob") {
                return Err(format!("edit object {blob} is not an existing blob: {row}"));
            }
        }
        Ok(())
    }

    /// Offline migration's one transaction, as `cmd_migrate`
    /// (`lib/185-migrate.sh`) runs it: build a root holding exactly
    /// `entries` (entry path and blob ID) from an empty tree, then create
    /// `refs/locks/state` and delete each legacy ref of `legacy` (full ref
    /// name and the object ID it was read at) in one `update-ref --no-deref
    /// --stdin` transaction, so the root appears only as every legacy ref
    /// goes. Nothing is retried: the caller asserts that no client runs.
    ///
    /// # Errors
    ///
    /// Returns [`Migration::Tree`] when the root cannot be built and
    /// [`Migration::Transaction`] when the transaction cannot start or Git
    /// reports its failure; then no ref has moved. Returns
    /// [`Migration::Uncertain`] when contact is lost, Git terminates without
    /// an exit code, or the Git call reaches its budget after starting. The
    /// transaction may have committed in these cases.
    pub fn migrate(
        &self,
        entries: &[Edit],
        legacy: &[(String, String)],
    ) -> Result<String, Migration> {
        let width = self.width(None).map_err(Migration::Tree)?;
        let next = self
            .successor(None, entries, width, None)
            .map_err(Migration::Tree)?;
        let mut script = format!("start\ncreate {STATE_REF} {next}\n");
        for (name, oid) in legacy {
            for word in ["delete ", name, " ", oid, "\n"] {
                script.push_str(word);
            }
        }
        script.push_str("prepare\ncommit\n");
        let output = self
            .run_transaction(script.as_bytes(), None, Capture::Combined)
            .map_err(|(error, _)| match error {
                Bounded::Spawn(error) => {
                    Migration::Transaction(format!("cannot run git update-ref: {error}"))
                }
                Bounded::Io(error) => Migration::Uncertain(format!(
                    "lost contact with git update-ref: {error}; whether the migration published is unknown"
                )),
                // No caller deadline: only the budget ends the call.
                Bounded::Deadline => Migration::Uncertain(format!(
                    "{}; whether the migration published is unknown",
                    self.budget_words()
                )),
            })?;
        match output.status.code() {
            Some(0) => Ok(next),
            Some(_) => Err(Migration::Transaction(transaction_text(&output.stdout))),
            None => Err(Migration::Uncertain(format!(
                "git update-ref terminated without an exit code ({})",
                output.status
            ))),
        }
    }

    fn seed(&self) -> u64 {
        self.seeds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next_u64()
    }
}

impl Backend for GitCli {
    fn write_blob(&self, bytes: &[u8], deadline: Option<Instant>) -> Result<String, WriteError> {
        let width = self.width(deadline).map_err(WriteError)?;
        let oid = self
            .step(
                "hash-object",
                &["hash-object", "-w", "--no-filters", "--stdin"],
                &[],
                bytes,
                deadline,
            )
            .map_err(WriteError)?;
        if !oid_of_width(&oid, width) {
            return Err(WriteError(format!("invalid blob object id {oid}")));
        }
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(oid.clone());
        Ok(oid)
    }

    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        deadline: Option<Instant>,
    ) -> Publication {
        let width = match self.width(deadline) {
            Ok(width) => width,
            Err(detail) => return Publication::Failed(detail),
        };
        if let Some(root) = expected.filter(|root| !oid_of_width(root, width)) {
            return Publication::Failed(format!("invalid expected root object id {root}"));
        }
        for edit in edits {
            let (Edit::Put { path, .. } | Edit::Delete { path }) = edit;
            if !valid_name(path.as_bytes()) {
                return Publication::Failed(format!("invalid state entry name {path}"));
            }
            if let Edit::Put { blob, .. } = edit
                && !oid_of_width(blob, width)
            {
                return Publication::Failed(format!("invalid blob object id {blob} for {path}"));
            }
        }
        if let Err(detail) = self.blobs_exist(edits, deadline) {
            return Publication::Failed(detail);
        }
        let next = match self.successor(expected, edits, width, deadline) {
            Ok(next) => next,
            Err(detail) => {
                return Publication::Failed(format!(
                    "could not build the successor state tree: {detail}"
                ));
            }
        };
        let script = match expected {
            Some(old) => format!("start\nupdate {STATE_REF} {next} {old}\nprepare\ncommit\n"),
            None => format!("start\ncreate {STATE_REF} {next}\nprepare\ncommit\n"),
        };
        let capture = if self.offline_publication {
            Capture::Combined
        } else {
            Capture::Separate
        };
        // Git does not identify a .lock file's owner. Retry the SAME candidate
        // to let an active publisher finish; never delete its lock.
        let mut backoff = Backoff::new(
            self.lock_retry,
            SplitMix64::new(self.seed()),
            self.clock.now(),
        );
        loop {
            if deadline.is_some_and(|deadline| self.clock.now() >= deadline) {
                return Publication::Failed(
                    "the deadline passed before the state root could be published".into(),
                );
            }
            let output = match self.run_transaction(script.as_bytes(), deadline, capture) {
                Ok(output) => output,
                Err((Bounded::Spawn(error), _)) => {
                    return Publication::Failed(format!("cannot run git update-ref: {error}"));
                }
                Err((Bounded::Io(error), _)) => {
                    return Publication::Uncertain(format!(
                        "lost contact with git update-ref: {error}"
                    ));
                }
                Err((Bounded::Deadline, Killed::Deadline)) => {
                    return Publication::Uncertain(
                        "git update-ref was killed at the deadline; the state root may have been published"
                            .into(),
                    );
                }
                Err((Bounded::Deadline, Killed::Budget)) => {
                    // The words of `publish_within_budget` (`lib/060-the-transition-plan.sh`).
                    return Publication::Uncertain(format!(
                        "could not publish the state root: {}; whether it published is unknown",
                        self.budget_words()
                    ));
                }
            };
            if output.status.success() {
                return Publication::Published(next);
            }
            let error = if self.offline_publication {
                transaction_text(&output.stdout)
            } else {
                text(&output.stderr)
            };
            if conflict(&error, expected) {
                return Publication::RootMismatch(error);
            }
            let busy = lock_busy(&error);
            let detail = if self.offline_publication {
                error
            } else {
                format!("could not publish the state root: {error}")
            };
            if !busy {
                return Publication::Failed(detail);
            }
            match backoff.next_delay(self.clock.now(), deadline) {
                Some(delay) => self.clock.sleep(delay),
                None => return Publication::LockBusy(detail),
            }
        }
    }
}

/// Only Git's old-value mismatch can ask for a new plan (`publication_conflict`).
fn conflict(error: &str, expected: Option<&str>) -> bool {
    let prefix = format!("cannot lock ref '{STATE_REF}': ");
    match expected {
        Some(old) => error.split(&prefix).skip(1).any(|rest| {
            rest.starts_with("is at ") && rest.contains(&format!(" but expected {old}"))
        }),
        None => error.contains(&format!("{prefix}reference already exists")),
    }
}

/// A files-backend ref lock that may belong to an active publisher
/// (`publication_lock_busy`).
fn lock_busy(error: &str) -> bool {
    let prefix = format!("cannot lock ref '{STATE_REF}': Unable to create ");
    error
        .split(&prefix)
        .skip(1)
        .any(|rest| rest.contains(&format!("{STATE_REF}.lock': File exists.")))
}

fn oid_of_width(oid: &str, width: usize) -> bool {
    oid.len() == width
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn text(output: &[u8]) -> String {
    String::from_utf8_lossy(output).trim_end().to_owned()
}

fn transaction_text(output: &[u8]) -> String {
    String::from_utf8_lossy(output)
        .trim_end_matches('\n')
        .to_owned()
}

/// Where a store's private scratch directories go: the store environment's
/// `TMPDIR`, or the system temporary directory.
pub(crate) fn temp_dir(store: &Store) -> PathBuf {
    store
        .environment
        .iter()
        .find(|(name, value)| name == "TMPDIR" && !value.is_empty())
        .map_or_else(std::env::temp_dir, |(_, value)| PathBuf::from(value))
}

/// A private directory, mode 0700, removed when dropped: one temporary index,
/// or the inputs of one batch of path hashes.
pub(crate) struct PrivateIndex(pub(crate) PathBuf);

impl PrivateIndex {
    fn create(parent: &Path) -> Result<Self, String> {
        Self::named(parent, "git-locks-index")
            .map_err(|error| format!("cannot create a private index directory: {error}"))
    }

    /// A new directory `<prefix>.<pid>.<n>.<random>` under `parent`.
    pub(crate) fn named(parent: &Path, prefix: &str) -> Result<Self, std::io::Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut random = SplitMix64::from_entropy();
        loop {
            let name = OsString::from(format!(
                "{prefix}.{}.{}.{:016x}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                random.next_u64()
            ));
            let path = parent.join(name);
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for PrivateIndex {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
