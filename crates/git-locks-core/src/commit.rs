//! The one publication retry loop every preview writer uses.
//!
//! Follows `commit_claims` (`lib/090-claim-planning.sh`) and `transact`
//! (`lib/060-the-transition-plan.sh`): read one root, check its whole-store
//! invariants (hashing every stored path in one batch, as the snapshot
//! validation does, and each other input once per invocation, as `path_ref`
//! does), ask the writer's [`Planner`] for a decision against it, write
//! the plan's record blobs, and publish the plan only over that root. A root
//! that moved between the read and the publication is re-read and replanned,
//! at most [`RetryPolicy::REPLAN`]'s attempts in all, so a refusal names what
//! actually won. A writer may also name a deadline ([`Planner::deadline`]):
//! no publication starts or keeps running past it, and a plan whose
//! publication gate is reached after it is not published; the root is read
//! again for the writer to decide against (git-stunts/locks#305). The Bash
//! reference copies this loop into each writer
//! (git-stunts/locks#14); the preview has this one.
//!
//! Error classes, as the Bash reference reports them: an unreadable root, a
//! root that breaks an invariant or a hash Git cannot compute is `store-read`
//! ([`CommitError::Read`]); a blob or publication Git refuses for any reason
//! but a moved root is `store-write` ([`CommitError::Write`]) at once, without
//! another attempt; and a root that still moves after the last attempt is a
//! `transaction` refusal ([`CommitError::Transaction`]) with Git's words.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use crate::decode::decode_observed;
use crate::predicates::ancestors;
use crate::retry::{Backoff, Clock, Random, RetryPolicy};
use crate::{
    After, Backend, Edit, Plan, Publication, ReadError, Record, Snapshot, State, Store, WriteError,
    validate_relations,
};

/// Where a writer may pause for a test to interleave another process: the
/// Bash reference's `GIT_LOCKS_PAUSE_AFTER_READ` and
/// `GIT_LOCKS_PAUSE_BEFORE_COMMIT` gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    /// After each read and validation of the root, before planning, where
    /// the Bash `snapshot` ends.
    AfterRead,
    /// After the record blobs are written, before each publication.
    BeforeCommit,
}

/// What a writer decided against one root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pass<T> {
    /// The request is refused against this root; nothing is written.
    Refused(T),
    /// Publish `plan`, whose writes name the blobs in `blobs`.
    Publish {
        /// The transitions, against the root the writer was given.
        plan: Plan,
        /// The bytes of every blob a planned write names, keyed by object ID
        /// or a temporary name resolved through [`Planner::accept_blob_write`].
        blobs: BTreeMap<String, Vec<u8>>,
        /// What the writer reports once the plan is published.
        value: T,
    },
}

/// How a commit ended without an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Committed<T> {
    /// The plan was published; `refs/locks/state` now names `root`.
    Published {
        /// The published root.
        root: String,
        /// The writer's value from the pass that was published.
        value: T,
    },
    /// The writer refused against the latest root; nothing was written.
    Refused(T),
}

/// Why a commit stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitError<E> {
    /// The root could not be read, breaks a whole-store invariant, or Git
    /// could not hash a planned object: `store-read`.
    Read(ReadError),
    /// Git refused a record blob or the publication for a reason other than
    /// a moved root: `store-write`. No further attempt is made.
    Write(String),
    /// The writer's own error.
    Plan(E),
    /// The root moved on every attempt: a `transaction` refusal. Git's
    /// message from the last attempt is kept.
    Transaction(String),
}

/// Reading roots and hashing objects in a store's object format.
pub trait Source {
    /// Read the store's one state root.
    ///
    /// # Errors
    ///
    /// Returns a [`ReadError`] when the root cannot be read whole.
    fn read_state(&self) -> Result<Snapshot, ReadError>;

    /// Observe the object ID when the snapshot decoder starts parsing a record.
    fn note_record_parse(&self, _oid: &str) {}

    /// Observe a snapshot after its records and relations pass the commit reader's checks.
    fn note_validated_snapshot(&self, _snapshot: &Snapshot) {}

    /// The object ID of a blob holding exactly `bytes`, without writing it
    /// (`git hash-object --stdin`).
    ///
    /// # Errors
    ///
    /// Returns a [`ReadError`] when Git cannot hash the bytes.
    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError>;

    /// The object IDs of blobs holding exactly each of `paths`, in order, from
    /// one batch (`hash_paths`); an empty list costs nothing.
    ///
    /// # Errors
    ///
    /// Returns a [`ReadError`] when the batch cannot be hashed.
    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError>;
}

impl Source for Store {
    fn read_state(&self) -> Result<Snapshot, ReadError> {
        Self::read_state(self)
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        Self::hash(self, bytes)
    }

    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        Self::hash_paths(self, paths)
    }
}

/// One writer's decisions: the clock it plans at and its plan against a root.
pub trait Planner {
    /// What the writer reports.
    type Value;
    /// The writer's own error.
    type Error;

    /// The lease clock for one attempt, read afresh for each, as `now_v` is
    /// after every snapshot.
    ///
    /// # Errors
    ///
    /// The writer's error when the clock cannot be read.
    fn now(&mut self) -> Result<u64, Self::Error>;

    /// Decide against `state`, a root that passed [`validate_relations`] at
    /// `now`. `hash` names blobs in the store's object format.
    ///
    /// # Errors
    ///
    /// The writer's error, which ends the commit.
    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Self::Value>, Self::Error>;

    /// The path keys the writer's plans name, such as a claim's requested
    /// paths. When the root lists paths, each key, with every prefix above
    /// it, is hashed in the one batch that hashes them, so naming its
    /// `paths/` and `dirs/` entries starts no Git process of its own. A key
    /// the plan does not name costs nothing more; one this list misses, or
    /// any key when the root lists no path, is hashed on its own. The
    /// default names none.
    fn paths(&self) -> Vec<String> {
        Vec::new()
    }

    /// Confirm the ID of a blob written for a granted plan. A writer using
    /// temporary names may accept Git's ID here and update its report.
    ///
    /// # Errors
    ///
    /// By default, returns a write error if the IDs differ.
    fn accept_blob_write(
        &self,
        planned: &str,
        written: &str,
        _value: &mut Self::Value,
    ) -> Result<(), WriteError> {
        if written == planned {
            Ok(())
        } else {
            Err(WriteError(format!(
                "Git wrote {written} where {planned} was planned"
            )))
        }
    }

    /// Called at each [`Gate`]; does nothing unless the writer pauses there.
    fn gate(&mut self, _gate: Gate) {}

    /// The instant on the commit's clock by which a publication must have
    /// ended; `None`, the default, sets none. [`commit`] passes it to the
    /// publication, which starts no Git call once it has passed and kills one
    /// still running when it arrives. When it has passed at the
    /// [`Gate::BeforeCommit`] gate, nothing is published: the root is read
    /// again and [`Planner::plan`] decides against it, so the writer reports
    /// what the store now shows. A writer that names a deadline refuses once
    /// it has passed; one that asks to publish again is a `store-write`
    /// error ([`CommitError::Write`]), and nothing is published.
    fn deadline(&self) -> Option<Instant> {
        None
    }

    /// Check the deadline and any additional time bound at the publication
    /// gate. A true result triggers one final read for the writer's refusal.
    ///
    /// # Errors
    /// The writer's error if a required clock cannot be read.
    fn publication_late(&mut self, deadline_reached: bool) -> Result<bool, Self::Error> {
        Ok(deadline_reached)
    }

    /// Called before each replan after a lost root comparison, once the
    /// retry pause has ended; an error ends the commit with it. A waiting
    /// admission's deadline stops replans here ([`crate::Deadlined`]).
    ///
    /// # Errors
    ///
    /// The writer's error when no further attempt may start.
    fn replan(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Hashes through the source, once per distinct input, keeping the first
/// failure. A failed hash returns an empty name; the loop checks for a
/// failure before it uses anything planned with one.
struct Hasher<'s> {
    source: &'s dyn Source,
    known: RefCell<BTreeMap<Vec<u8>, String>>,
    failure: RefCell<Option<ReadError>>,
}

impl Hasher<'_> {
    fn hash(&self, bytes: &[u8]) -> String {
        if let Some(oid) = self.known.borrow().get(bytes) {
            return oid.clone();
        }
        if self.failure.borrow().is_some() {
            return String::new();
        }
        match self.source.hash(bytes) {
            Ok(oid) => {
                self.known.borrow_mut().insert(bytes.to_vec(), oid.clone());
                oid
            }
            Err(error) => {
                *self.failure.borrow_mut() = Some(error);
                String::new()
            }
        }
    }

    fn check(&self) -> Result<(), ReadError> {
        self.failure.borrow_mut().take().map_or(Ok(()), Err)
    }

    /// Hash every path a lock record of `state` lists that this hasher has
    /// not seen, in one batch, as the snapshot validation's `hash_paths` does.
    /// When that batch runs, it also hashes every unseen one of `requested`
    /// and every prefix above one. With no stored path to hash, no batch
    /// runs, as in the reference, which then needs no `TMPDIR` storage here
    /// and hashes each requested key on its own.
    fn stored_paths(&self, state: &State, requested: &[String]) -> Result<(), ReadError> {
        let mut todo: Vec<&str> = Vec::new();
        {
            let known = self.known.borrow();
            let mut queued = BTreeSet::new();
            let stored = state.entries.iter().flat_map(|entry| match &entry.record {
                Record::Lock(lock) => lock.paths(),
                _ => &[],
            });
            for path in stored {
                if !known.contains_key(path.as_bytes()) && queued.insert(path.as_str()) {
                    todo.push(path);
                }
            }
            if !todo.is_empty() {
                let requested = requested
                    .iter()
                    .flat_map(|path| ancestors(path).chain(std::iter::once(path.as_str())));
                for path in requested {
                    if !known.contains_key(path.as_bytes()) && queued.insert(path) {
                        todo.push(path);
                    }
                }
            }
        }
        let hashes = self.source.hash_paths(&todo)?;
        let mut known = self.known.borrow_mut();
        for (path, oid) in todo.into_iter().zip(hashes) {
            known.insert(path.as_bytes().to_vec(), oid);
        }
        Ok(())
    }
}

/// The `store-write` detail of a writer that asks to publish again after its
/// deadline passed ([`Planner::deadline`]).
const LATE: &str = "the deadline passed before the state root could be published";

/// The edits that publish `plan`: a write puts its blob, a delete of a
/// present entry removes it, and a verify changes nothing (the root
/// comparison enforces every expectation).
fn edits(plan: &Plan, written: &BTreeMap<String, String>) -> Vec<Edit> {
    plan.transitions()
        .filter_map(|(entry, transition)| {
            let path = String::from_utf8_lossy(entry).into_owned();
            match &transition.after {
                After::Write(blob) => Some(Edit::Put {
                    path,
                    blob: written.get(blob).unwrap_or(blob).clone(),
                }),
                After::Delete => transition.before.is_some().then_some(Edit::Delete { path }),
                After::Verify => None,
            }
        })
        .collect()
}

/// Read, check, plan, write and publish until the plan is published, the
/// writer refuses, or an error ends it. A moved root pauses on `clock` under
/// `policy` with jitter from `random`, asks [`Planner::replan`], then starts
/// again from the read.
///
/// # Errors
///
/// Returns a [`CommitError`] as the module documentation describes.
pub fn commit<P: Planner>(
    source: &dyn Source,
    backend: &dyn Backend,
    clock: &dyn Clock,
    policy: RetryPolicy,
    random: impl Random,
    planner: &mut P,
) -> Result<Committed<P::Value>, CommitError<P::Error>> {
    let hasher = Hasher {
        source,
        known: RefCell::new(BTreeMap::new()),
        failure: RefCell::new(None),
    };
    let hash = |bytes: &[u8]| hasher.hash(bytes);
    let requested = planner.paths();
    let mut backoff = Backoff::new(policy, random, clock.now());
    // Whether a publication gate was already reached after the writer's
    // deadline.
    let mut late = false;
    loop {
        let snapshot = source.read_state().map_err(CommitError::Read)?;
        let now = planner.now().map_err(CommitError::Plan)?;
        let state = decode_observed(&snapshot, |oid| source.note_record_parse(oid))
            .map_err(CommitError::Read)?;
        hasher
            .stored_paths(&state, &requested)
            .map_err(CommitError::Read)?;
        let checked = validate_relations(&state, now, |path| hash(path.as_bytes()));
        hasher.check().map_err(CommitError::Read)?;
        checked.map_err(CommitError::Read)?;
        source.note_validated_snapshot(&snapshot);
        planner.gate(Gate::AfterRead);
        let pass = planner.plan(&state, now, &hash);
        hasher.check().map_err(CommitError::Read)?;
        let (plan, blobs, mut value) = match pass.map_err(CommitError::Plan)? {
            Pass::Refused(value) => return Ok(Committed::Refused(value)),
            Pass::Publish { plan, blobs, value } => (plan, blobs, value),
        };
        if late {
            return Err(CommitError::Write(LATE.into()));
        }
        let mut resolved = BTreeMap::new();
        for (oid, bytes) in blobs {
            let written = backend
                .write_blob(&bytes, None)
                .map_err(|error| CommitError::Write(error.to_string()))?;
            planner
                .accept_blob_write(&oid, &written, &mut value)
                .map_err(|error| CommitError::Write(error.to_string()))?;
            if written != oid {
                resolved.insert(oid, written);
            }
        }
        planner.gate(Gate::BeforeCommit);
        // A plan made in time can reach its publication late; a compare-and-
        // swap proves only that the root did not move, not that no deadline
        // passed meanwhile (git-stunts/locks#305).
        let deadline = planner.deadline();
        let deadline_reached = deadline.is_some_and(|deadline| clock.now() >= deadline);
        if planner
            .publication_late(deadline_reached)
            .map_err(CommitError::Plan)?
        {
            late = true;
            continue;
        }
        // The gate can tighten the budget after sampling the lease clock again.
        let deadline = planner.deadline();
        let detail = match backend.publish(plan.observed_root(), &edits(&plan, &resolved), deadline)
        {
            Publication::Published(root) => return Ok(Committed::Published { root, value }),
            Publication::RootMismatch(detail) => detail,
            Publication::LockBusy(detail)
            | Publication::Failed(detail)
            | Publication::Uncertain(detail) => return Err(CommitError::Write(detail)),
        };
        match backoff.next_delay(clock.now(), None) {
            Some(delay) => clock.sleep(delay),
            None => return Err(CommitError::Transaction(detail)),
        }
        planner.replan().map_err(CommitError::Plan)?;
    }
}
