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
//! the ref still holds the expected one, with [`Backoff`] for retries and an
//! optional per-call budget ([`GIT_BUDGET`]). Its claim planner ([`plan_claim`], [`plan_batch`]) turns a decoded
//! root and the requested claims into a plan and a [`Decision`] per claim
//! without running Git. Its semaphore planners ([`plan_sem_create`],
//! [`plan_sem_acquire`], [`plan_sem_release`], [`plan_sem_delete`]) and
//! [`view_sem`] do the same for semaphores, admitting several semaphores
//! together or not at all. Its lifecycle planners ([`plan_extend`],
//! [`plan_release`], [`plan_sweep`]) renew a lease, release jobs with their
//! descendants, and sweep every expired family the same way. Its one
//! publication retry loop ([`commit`]) reads a
//! root, checks its invariants, asks a writer's [`Planner`] for a plan, and
//! publishes it over that root, replanning a lost race a bounded number of
//! times. Its one acquire-and-wait loop ([`acquire_and_wait`]) repeats
//! admission passes under the admission deadline; the admission API
//! ([`plan_admission`], [`admit`], [`reverify`], [`release`]) admits every
//! requested path and semaphore slot of one acquisition together, returns an
//! [`Owned`] handle only after reverifying every member, renews every member
//! in one publication for `with --renew` ([`plan_renewal`], [`renew`]), and
//! releases the still-owned members guarded by the acquisition. Its [`diagnose`] reports
//! `doctor`'s structural findings for one snapshot, decoding each entry on
//! its own and evaluating every relationship through
//! [`diagnose_relations`]. Nothing in `bin/git-locks` calls it.

mod acquire;
mod admission;
mod batch;
mod claim;
mod commit;
mod decode;
mod doctor;
mod git;
mod lifecycle;
mod plan;
mod predicates;
mod publication_guard;
mod publish;
mod read;
mod recovery;
mod retry;
mod selection;
mod semaphore;
mod wait;

pub use selection::{
    SelectError, SelectedStore, Selection, StoreSource, select_existing_store, select_store,
};

pub use acquire::{
    AdmitError, Admitted, Lease, Owned, Refused, Released, Renewed, Reverified, admit, release,
    renew, reverify,
};
pub use admission::{
    AdmissionDecision, AdmissionError, AdmissionPlanned, AdmissionRefusal, AdmissionRequest,
    Claimant, CleanupPlanned, Loss, LossReason, RenewalDecision, RenewalPlanned, admission_losses,
    plan_admission, plan_cleanup, plan_renewal,
};
pub use wait::{
    ClockFault, Deadline, Deadlined, PassEnd, Stopped, SystemWaitClock, WaitClock, Waited,
    acquire_and_wait,
};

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
pub use doctor::{DOCTOR_CHECKS, Finding, HookPolicy, diagnose};
pub use lifecycle::{
    ExtendDecision, ExtendPlanned, ExtendRequest, LifecycleError, ReleaseDecision, ReleasePlanned,
    ReleaseRequest, RenewalRefusal, SweepPlanned, Swept, plan_extend, plan_release, plan_sweep,
};
pub use plan::{After, Plan, PlanConflict, Transition};
pub use predicates::{
    FamilyFault, Violation, ancestors, covers, diagnose_relations, family_admissible, has_children,
    has_room, holders_agree, is_live, lease_expiry, lease_room, live_slot_count, on_parent_cycle,
    remaining, renewed_expiry, validate_relations, within_capacity,
};
pub use publication_guard::{
    GuardAcquireError, PublicationGuard, PublicationGuardRecovery, PublicationOutcome,
    PublicationRefEdit,
};
pub use publish::{Backend, Edit, GIT_BUDGET, GitCli, Migration, Publication, WriteError};
pub use recovery::{
    RecoveryDecision, RecoveryFinding, RecoveryPlan, RecoveryProblem, plan_recovery,
};
pub use retry::{Backoff, Clock, Random, RetryPolicy, SplitMix64, SystemClock};
pub use semaphore::{
    SemAcquire, SemClaim, SemCreate, SemDecision, SemPlanError, SemPlanned, SemRefusal, SemRelease,
    SemView, SlotGrant, SlotView, plan_sem_acquire, plan_sem_create, plan_sem_delete,
    plan_sem_release, view_sem,
};

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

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
    /// The budget of each Git call that reads or hashes; publication has its
    /// own in the backend ([`GitCli::with_budget`]).
    read_budget: Option<git::Budget>,
    /// Whether store selection already showed that Git recognizes `git_dir`
    /// as a repository ([`Store::selected`]).
    selected: bool,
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
            read_budget: None,
            selected: false,
        }
    }

    /// The same store, after [`select_store`] validated it: its
    /// `rev-parse --is-bare-repository` already showed that Git recognizes
    /// the path as a repository. A read then starts at the state refs and
    /// skips its own `rev-parse --git-dir`, as the Bash `snapshot` does after
    /// `validate_store`, so one command spends no more Git processes than the
    /// reference (the budgets in `test/test.sh`). A path that stops being a
    /// repository after selection is still `store-read`: Git then cannot
    /// enumerate the state refs.
    #[must_use]
    pub fn selected(self) -> Self {
        Self {
            selected: true,
            ..self
        }
    }

    /// The same store, giving each Git call that reads its root or hashes
    /// ([`Self::read_state`], [`Self::hash`], [`Self::hash_paths`]) at most
    /// `limit` on `clock`. A call past it is killed, and the read fails with
    /// [`ReadError::Operational`] naming the budget.
    #[must_use]
    pub fn with_read_budget(mut self, limit: std::time::Duration, clock: Arc<dyn Clock>) -> Self {
        self.read_budget = Some(git::Budget { limit, clock });
        self
    }

    /// The store's Git, under its read budget if it has one.
    fn runner(&self) -> git::Runner {
        git::Runner::new(&self.git_dir, &self.environment).with_budget(self.read_budget.clone())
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
        read::read_state(&self.runner(), self.selected)
    }

    /// Read the store as offline migration does (`SNAP_LEGACY_ALLOWED` in
    /// `lib/050-the-snapshot.sh`): its root as [`Self::read_state`] reads
    /// it, or, when no root exists, every legacy per-entry ref under
    /// `refs/locks/` as an entry named without that prefix, in a snapshot
    /// with no root. The read runs under the store's read budget
    /// ([`Self::with_read_budget`]), as [`Self::read_state`] does.
    ///
    /// # Errors
    ///
    /// Returns a [`ReadError`] as [`Self::read_state`] does,
    /// [`ReadError::Authority`] when a root and legacy refs coexist, and
    /// [`ReadError::UnsupportedFormat`] for a legacy entry name outside the
    /// root's entry rule, which no later read of a migrated root accepts
    /// (the Bash reference migrates it).
    pub fn read_legacy_state(&self) -> Result<Snapshot, ReadError> {
        read::read_legacy_state(&self.runner(), self.selected)
    }

    /// Read authority for offline recovery, preserving the raw record bytes
    /// so the recovery command can report why a normal text read would refuse.
    ///
    /// # Errors
    /// Returns the same authority and Git read errors as [`Self::read_legacy_state`].
    pub fn read_recovery_state(&self) -> Result<Snapshot, ReadError> {
        let runner = git::Runner::new(&self.git_dir, &self.environment)
            .with_budget(self.read_budget.clone());
        read::read_recovery_state(&runner, self.selected)
    }

    /// A `git` command against the store under its isolation policy, with
    /// hooks and fsmonitor off, `ARGS` after `--git-dir`, stdin closed and
    /// stdout and stderr piped, for the offline commands that run Git
    /// plumbing the read and publication paths do not (`count-objects`,
    /// `rev-list`, `gc`).
    #[must_use]
    pub fn git_command<S: AsRef<std::ffi::OsStr>>(&self, args: &[S]) -> std::process::Command {
        git::Runner::new(&self.git_dir, &self.environment).command(args)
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
        let runner = self.runner();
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

    /// Check that a private scratch directory can be created in the store
    /// environment's temporary directory. Remove it before returning.
    ///
    /// # Errors
    ///
    /// Returns the underlying I/O error if the directory cannot be created.
    pub fn check_scratch_space(&self) -> std::io::Result<()> {
        publish::PrivateIndex::named(&publish::temp_dir(self), "git-locks-scratch").map(drop)
    }

    /// The object IDs of blobs holding exactly each of `paths`, in order, from
    /// one Git process, as `hash_paths` (`lib/035-path-hashes.sh`) computes
    /// them: each path becomes a file with a numeric name in a private
    /// directory under the store environment's `TMPDIR`, and `hash-object
    /// --no-filters --stdin-paths`, run in that directory, hashes them all by
    /// those relative names, so any `TMPDIR` works, a newline in it included.
    /// An empty list runs nothing.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Operational`] when the private directory or an
    /// input file cannot be written, or Git fails or prints anything but one
    /// object ID per path.
    pub fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let fail = |detail: String| ReadError::Operational(detail);
        let parent = publish::temp_dir(self);
        let scratch =
            publish::PrivateIndex::named(&parent, "git-locks-hashes").map_err(|error| {
                fail(format!(
                    "cannot create temporary path-hashing storage: {error}"
                ))
            })?;
        let mut list = Vec::new();
        for (number, path) in paths.iter().enumerate() {
            let name = number.to_string();
            std::fs::write(scratch.0.join(&name), path.as_bytes())
                .map_err(|_| fail("cannot write temporary path-hashing input".to_owned()))?;
            list.extend_from_slice(name.as_bytes());
            list.push(b'\n');
        }
        // Git runs in the private directory, so the store must not be named
        // relative to this process's directory.
        let git_dir = std::path::absolute(&self.git_dir)
            .map_err(|error| fail(format!("cannot resolve the store path: {error}")))?;
        let runner = git::Runner::new(&git_dir, &self.environment)
            .with_budget(self.read_budget.clone())
            .in_directory(&scratch.0);
        let output = runner
            .run_with_input(&["hash-object", "--no-filters", "--stdin-paths"], list)
            .map_err(|error| fail(format!("cannot run git hash-object: {error}")))?;
        if !output.status.success() {
            return Err(fail(format!(
                "hash-object exited {}: {}",
                output.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&output.stderr).trim_end()
            )));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let hashes: Vec<String> = text.lines().map(str::to_owned).collect();
        if let Some(bad) = hashes.iter().find(|oid| !batch::valid_oid(oid)) {
            return Err(fail(format!("hash-object line does not parse: {bad}")));
        }
        if hashes.len() != paths.len() {
            return Err(fail(format!(
                "hash-object returned {} hashes for {} paths",
                hashes.len(),
                paths.len()
            )));
        }
        Ok(hashes)
    }
}
