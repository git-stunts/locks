//! Non-default Rust core for git-locks.
//!
//! This crate reads the entries and blob bytes of one `refs/locks/state` root
//! through Git CLI plumbing run under the store's isolation policy. It does
//! not decode or validate records, write objects, select a store, or publish a
//! root. Nothing in `bin/git-locks` calls it.

mod batch;
mod git;
mod read;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// The one ref that holds a store's state authority.
pub const STATE_REF: &str = "refs/locks/state";

/// One `ls-tree -r` row of the state tree, kept as Git reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The octal mode, such as `100644`.
    pub mode: String,
    /// The object type; always `blob` in an accepted snapshot.
    pub kind: String,
    /// The lowercase hexadecimal object ID.
    pub oid: String,
    /// The entry path relative to the root, as raw bytes.
    pub name: Vec<u8>,
}

/// A raw, undecoded read of one immutable state root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The root tree's object ID, or `None` for a store with no root.
    pub root: Option<String>,
    /// Every entry of the root tree, in `ls-tree -r` order.
    pub entries: Vec<Entry>,
    /// The exact bytes of every blob an entry names, by object ID.
    pub blobs: BTreeMap<String, Vec<u8>>,
}

/// Why a store could not be read. Every kind maps to the `store-read` reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// The state authority is symbolic, dangling, cyclic, unreadable, duplicated or
    /// replaced or accompanied by legacy per-entry refs.
    Authority(String),
    /// The root or an entry has a shape this reader does not support, such as a
    /// non-tree root or a non-blob entry.
    UnsupportedFormat(String),
    /// An object the root names is missing or corrupt, or Git's object output is
    /// truncated or malformed.
    Corrupt(String),
    /// Git could not be run, or failed for a reason outside the store's content.
    Operational(String),
}

impl ReadError {
    /// The public error reason every read error reports.
    #[must_use]
    pub const fn reason(&self) -> &'static str {
        "store-read"
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, detail) = match self {
            Self::Authority(detail) => ("state authority", detail),
            Self::UnsupportedFormat(detail) => ("unsupported format", detail),
            Self::Corrupt(detail) => ("corrupt or missing object", detail),
            Self::Operational(detail) => ("operational failure", detail),
        };
        write!(f, "{kind}: {detail}")
    }
}

impl std::error::Error for ReadError {}

/// A lock store: a Git directory read through isolated plumbing.
#[derive(Clone, Debug)]
pub struct Store {
    git_dir: PathBuf,
    environment: Vec<(OsString, OsString)>,
}

impl Store {
    /// A store at `git_dir`, run from this process's environment after isolation.
    #[must_use]
    pub fn open(git_dir: impl Into<PathBuf>) -> Self {
        Self::with_environment(git_dir, std::env::vars_os())
    }

    /// A store at `git_dir`, run from `environment` after isolation. The
    /// isolation policy removes every inherited `GIT_*` variable except
    /// `GIT_LOCKS_*`, as the Bash reference's `store_git` does.
    #[must_use]
    pub fn with_environment(
        git_dir: impl Into<PathBuf>,
        environment: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Self {
        Self {
            git_dir: git_dir.into(),
            environment: environment.into_iter().collect(),
        }
    }

    /// Read the entries and blob bytes of the store's one state root.
    ///
    /// A store with no root is an empty snapshot, not an error.
    ///
    /// # Errors
    ///
    /// Returns a [`ReadError`] when the authority, the root's shape, an object
    /// or Git itself prevents a complete read.
    pub fn read_state(&self) -> Result<Snapshot, ReadError> {
        read::read_state(&git::Runner::new(&self.git_dir, &self.environment))
    }
}
