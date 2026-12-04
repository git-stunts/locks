//! Non-default Rust core for git-locks.
//!
//! This crate reads the entries and blob bytes of one `refs/locks/state` root
//! through Git CLI plumbing run under the store's isolation policy, decodes
//! them into typed records that keep their stored bytes, and models a
//! transition plan against that root. [`select_store`] selects, creates and
//! validates a caller's store as `resolve_store` does. Its predicates module
//! defines each reservation invariant once and checks the relations between a
//! root's records in a mutation mode and a diagnosis mode. Its Git CLI
//! [`Backend`] writes record blobs and publishes a successor root only while
//! the ref still holds the expected one, with jittered [`Backoff`] for
//! retries. Its claim planner ([`plan_claim`], [`plan_batch`]) turns a decoded
//! root and the requested claims into a plan and a [`Decision`] per claim
//! without running Git. Its one publication retry loop ([`commit`]) reads a
//! root, checks its invariants, asks a writer's [`Planner`] for a plan, and
//! publishes it over that root, replanning a lost race a bounded number of
//! times. Nothing in `bin/git-locks` calls it.

mod batch;
mod claim;
mod commit;
mod decode;
mod git;
mod plan;
mod predicates;
mod publish;
mod read;
mod retry;
mod selection;

pub use selection::{SelectError, SelectedStore, StoreSource, select_store};

pub use claim::{
    ClaimRequest, Decision, Grant, ParentDetail, PlanError, Planned, Refusal, plan_batch,
    plan_claim,
};
pub use commit::{CommitError, Committed, Gate, Pass, Planner, Source, commit};
pub use decode::{
    Acquisition, LOCK_SCHEMA, LockRecord, RawRecord, Record, RecordClass, RecordError,
    RecordProblem, SEMAPHORE_SCHEMA, SLOT_COUNT_MAX, SLOT_SCHEMA, SemaphoreMeta, SlotRecord, State,
    StateEntry, WEIGHTED_SLOT_SCHEMA, decode,
};
pub use plan::{After, Plan, PlanConflict, Transition};
pub use predicates::{
    FamilyFault, Violation, ancestors, covers, diagnose_relations, family_admissible, has_children,
    has_room, holders_agree, is_live, live_slot_count, on_parent_cycle, validate_relations,
    within_capacity,
};
pub use publish::{Backend, Edit, GitCli, Publication, WriteError};
pub use retry::{Backoff, Clock, Random, RetryPolicy, SplitMix64, SystemClock};

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// The one ref that holds a store's state authority.
pub const STATE_REF: &str = "refs/locks/state";

/// One `ls-tree -r` row of the state tree, kept as Git reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The octal mode; always `100644` in an accepted snapshot.
    pub mode: String,
    /// The object type; always `blob` in an accepted snapshot.
    pub kind: String,
    /// The lowercase hexadecimal object ID.
    pub oid: String,
    /// The entry path relative to the root, as Git reported it. An accepted name
    /// matches `^[A-Za-z0-9][A-Za-z0-9._/-]*$` with no empty, `.` or `..` component.
    pub name: Vec<u8>,
}

/// An undecoded read of one immutable state root. Entries pass the read checks of
/// the Bash `snapshot` (`lib/050-the-snapshot.sh`): ordinary `100644` blobs, valid
/// and unique names, and records without NUL bytes. Records are not decoded or
/// validated here; [`decode`] does that.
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
    /// The state authority is symbolic, dangling, cyclic, unreadable or duplicated,
    /// or legacy per-entry refs exist alone or beside it.
    Authority(String),
    /// The root or an entry has a shape this reader does not support, such as a
    /// non-tree root, a non-blob or non-`100644` entry, an invalid entry name or a
    /// record that contains a NUL byte.
    UnsupportedFormat(String),
    /// An object the root names is missing or corrupt, the tree holds a duplicate
    /// entry, or Git's object output is truncated or malformed.
    Corrupt(String),
    /// Git could not be run, the store path is not a Git repository, or Git
    /// failed for a reason outside the store's content.
    Operational(String),
    /// An entry's record is refused by [`decode`]: an unknown entry, an
    /// unsupported schema, or a malformed record ([`RecordError::problem`]'s
    /// [`RecordProblem::class`] tells them apart).
    Record(RecordError),
    /// The records are each valid but break a relationship between them:
    /// [`validate_relations`] refuses the root.
    Relation(Violation),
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
            Self::Relation(violation) => return write!(f, "inconsistent state: {violation}"),
            Self::Record(error) => {
                let kind = match error.problem.class() {
                    RecordClass::UnsupportedFormat => "unsupported format",
                    RecordClass::Malformed => "malformed record",
                };
                return write!(f, "{kind}: {error}");
            }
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

    /// The object ID of a blob holding exactly `bytes` in the store's object
    /// format, without writing it, as `path_ref` asks `git hash-object
    /// --stdin` for a path's.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Operational`] when Git cannot hash the bytes or
    /// prints something other than one object ID.
    pub fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        let runner = git::Runner::new(&self.git_dir, &self.environment);
        let output = runner
            .run_with_input(&["hash-object", "--stdin"], bytes.to_vec())
            .map_err(|error| {
                ReadError::Operational(format!("could not hash an object: {error}"))
            })?;
        let said = String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned();
        if !output.status.success() {
            let error = String::from_utf8_lossy(&output.stderr);
            return Err(ReadError::Operational(format!(
                "could not hash an object: {}",
                error.trim_end()
            )));
        }
        if !batch::valid_oid(&said) {
            return Err(ReadError::Operational(format!(
                "hash-object returned an invalid object id: {said}"
            )));
        }
        Ok(said)
    }
}
