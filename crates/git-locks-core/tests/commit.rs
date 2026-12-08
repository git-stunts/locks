//! The one publication retry loop (git-stunts/locks#150) on a fake store, a
//! fake backend and a fake clock: a moved root is re-read and replanned, at
//! most 200 attempts in all, ending in a `transaction` refusal with Git's
//! words; a refused blob or publication is `store-write` after one attempt;
//! an unreadable root, a broken invariant or a failed hash is `store-read`
//! before anything is written; and a refusal writes nothing. No test sleeps.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use git_locks_core::{
    After, Backend, Clock, CommitError, Committed, Edit, Gate, Pass, Plan, Planner, Publication,
    ReadError, RetryPolicy, Snapshot, Source, SplitMix64, State, WriteError, commit,
};

mod support {
    pub mod objects;
}
use support::objects::{FORMATS, blob_oid, snapshot};

/// A store that always holds `snapshot`, or fails to read, and hashes in
/// SHA-1 unless told to fail; it records every hash request.
struct FakeSource {
    snapshot: Result<Snapshot, ReadError>,
    hash_fails: bool,
    batch_fails: bool,
    reads: RefCell<usize>,
    singles: RefCell<Vec<Vec<u8>>>,
    batches: RefCell<Vec<Vec<String>>>,
}

impl FakeSource {
    fn empty() -> Self {
        Self {
            snapshot: Ok(Snapshot::default()),
            hash_fails: false,
            batch_fails: false,
            reads: RefCell::new(0),
            singles: RefCell::new(Vec::new()),
            batches: RefCell::new(Vec::new()),
        }
    }
}

impl Source for FakeSource {
    fn read_state(&self) -> Result<Snapshot, ReadError> {
        *self.reads.borrow_mut() += 1;
        self.snapshot.clone()
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        self.singles.borrow_mut().push(bytes.to_vec());
        if self.hash_fails {
            return Err(ReadError::Operational("could not hash an object".into()));
        }
        Ok(blob_oid("sha1", bytes))
    }

    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        self.batches
            .borrow_mut()
            .push(paths.iter().map(|path| (*path).to_owned()).collect());
        if self.batch_fails {
            return Err(ReadError::Operational(
                "cannot create temporary path-hashing storage".into(),
            ));
        }
        Ok(paths
            .iter()
            .map(|path| blob_oid("sha1", path.as_bytes()))
            .collect())
    }
}

/// A root holding one live lock `a` over `x` and `y/`, with its path index.
fn one_lock() -> Snapshot {
    let record = b"schema: git-locks/1\njob: a\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a-a\npaths:\nx\ny/\n";
    let x = format!("paths/{}", blob_oid(FORMATS[0], b"x"));
    let y = format!("paths/{}", blob_oid(FORMATS[0], b"y/"));
    snapshot(
        FORMATS[0],
        &[
            ("jobs/a", record.as_slice()),
            (x.as_str(), record.as_slice()),
            (y.as_str(), record.as_slice()),
        ],
    )
}

/// A backend that answers publications from a script (repeating the last
/// answer) and records every call.
struct FakeBackend {
    write: Result<(), WriteError>,
    wrong_oid: bool,
    answers: RefCell<VecDeque<Publication>>,
    writes: RefCell<Vec<Vec<u8>>>,
    publications: RefCell<Vec<(Option<String>, Vec<Edit>)>>,
}

impl FakeBackend {
    fn answering(answers: &[Publication]) -> Self {
        Self {
            write: Ok(()),
            wrong_oid: false,
            answers: RefCell::new(answers.iter().cloned().collect()),
            writes: RefCell::new(Vec::new()),
            publications: RefCell::new(Vec::new()),
        }
    }
}

impl Backend for FakeBackend {
    fn write_blob(&self, bytes: &[u8], _deadline: Option<Instant>) -> Result<String, WriteError> {
        self.writes.borrow_mut().push(bytes.to_vec());
        self.write.clone()?;
        if self.wrong_oid {
            return Ok("0".repeat(40));
        }
        Ok(blob_oid("sha1", bytes))
    }

    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        _deadline: Option<Instant>,
    ) -> Publication {
        self.publications
            .borrow_mut()
            .push((expected.map(str::to_owned), edits.to_vec()));
        let mut answers = self.answers.borrow_mut();
        if answers.len() > 1 {
            answers.pop_front().expect("an answer")
        } else {
            answers.front().cloned().expect("an answer")
        }
    }
}

/// A clock that only moves when the loop pauses on it.
struct FakeClock {
    base: Instant,
    slept: Mutex<Vec<Duration>>,
}

impl FakeClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            slept: Mutex::new(Vec::new()),
        }
    }

    fn pauses(&self) -> Vec<Duration> {
        self.slept.lock().expect("pauses").clone()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.base + self.pauses().iter().sum::<Duration>()
    }

    fn sleep(&self, duration: Duration) {
        self.slept.lock().expect("pauses").push(duration);
    }
}

/// A writer that plans one record at `jobs/a`, plus a delete and a verify,
/// or refuses, and records what it saw. Its clock advances by one at each
/// reading, so each plan shows which reading it was given.
struct Writer {
    refuse: bool,
    plans: usize,
    clock: u64,
    events: Vec<String>,
}

impl Writer {
    fn new(refuse: bool) -> Self {
        Self {
            refuse,
            plans: 0,
            clock: 1_000_000,
            events: Vec::new(),
        }
    }
}

impl Planner for Writer {
    type Value = usize;
    type Error = String;

    fn now(&mut self) -> Result<u64, String> {
        self.clock += 1;
        Ok(self.clock)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<usize>, String> {
        self.plans += 1;
        self.events.push(format!("plan at {now}"));
        if self.refuse {
            return Ok(Pass::Refused(self.plans));
        }
        let bytes = format!("record {}\n", self.plans).into_bytes();
        let oid = hash(&bytes);
        let mut plan = Plan::new(state.root.clone());
        let other = blob_oid("sha1", b"old");
        plan.set(b"jobs/a", None, After::Write(oid.clone()))
            .expect("write");
        plan.set(b"jobs/gone", Some(&other), After::Delete)
            .expect("delete");
        plan.set(b"jobs/absent", None, After::Delete)
            .expect("delete of an absent entry");
        plan.set(b"paths/kept", Some(&other), After::Verify)
            .expect("verify");
        Ok(Pass::Publish {
            plan,
            blobs: BTreeMap::from([(oid, bytes)]),
            value: self.plans,
        })
    }

    fn gate(&mut self, gate: Gate) {
        self.events.push(format!("{gate:?}"));
    }
}

fn mismatch() -> Publication {
    Publication::RootMismatch(
        "fatal: cannot lock ref 'refs/locks/state': is at 1111 but expected 2222".into(),
    )
}

#[test]
fn the_replan_policy_allows_two_hundred_attempts() {
    assert_eq!(RetryPolicy::REPLAN.attempts, 200);
}

#[test]
fn a_moved_root_is_reread_and_replanned_until_it_publishes() {
    let source = FakeSource::empty();
    let backend =
        FakeBackend::answering(&[mismatch(), mismatch(), Publication::Published("r".into())]);
    let clock = FakeClock::new();
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(1),
        &mut writer,
    );
    assert_eq!(
        result,
        Ok(Committed::Published {
            root: "r".into(),
            value: 3
        })
    );
    assert_eq!(*source.reads.borrow(), 3);
    assert_eq!(clock.pauses().len(), 2);
    // Each attempt plans at a fresh clock reading, as `now_v` is refreshed
    // after every snapshot.
    assert_eq!(
        writer.events,
        [
            "AfterRead",
            "plan at 1000001",
            "BeforeCommit",
            "AfterRead",
            "plan at 1000002",
            "BeforeCommit",
            "AfterRead",
            "plan at 1000003",
            "BeforeCommit",
        ]
    );
    // The last attempt's record is written; a verify and a delete of an
    // absent entry publish no edit.
    let publications = backend.publications.borrow();
    let (expected, edits) = publications.last().expect("a publication");
    assert_eq!(*expected, None);
    assert_eq!(
        *edits,
        [
            Edit::Put {
                path: "jobs/a".into(),
                blob: blob_oid("sha1", b"record 3\n"),
            },
            Edit::Delete {
                path: "jobs/gone".into()
            },
        ]
    );
    assert_eq!(
        backend.writes.borrow().last(),
        Some(&b"record 3\n".to_vec())
    );
}

#[test]
fn a_root_that_keeps_moving_is_a_transaction_refusal_after_two_hundred_attempts() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[mismatch()]);
    let clock = FakeClock::new();
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(2),
        &mut writer,
    );
    let Publication::RootMismatch(words) = mismatch() else {
        unreachable!()
    };
    assert_eq!(result, Err(CommitError::Transaction(words)));
    assert_eq!(backend.publications.borrow().len(), 200);
    assert_eq!(*source.reads.borrow(), 200);
    assert_eq!(clock.pauses().len(), 199);
    for pause in clock.pauses() {
        assert!(
            Duration::from_millis(5) <= pause && pause <= Duration::from_millis(20),
            "{pause:?}"
        );
    }
}

#[test]
fn a_refused_blob_is_store_write_after_one_attempt() {
    let source = FakeSource::empty();
    let mut backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    backend.write = Err(WriteError(
        "unable to write object: Permission denied".into(),
    ));
    let clock = FakeClock::new();
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(3),
        &mut writer,
    );
    assert_eq!(
        result,
        Err(CommitError::Write(
            "could not write the record: unable to write object: Permission denied".into()
        ))
    );
    assert_eq!(*source.reads.borrow(), 1);
    assert_eq!(backend.writes.borrow().len(), 1);
    assert!(backend.publications.borrow().is_empty());
    assert!(clock.pauses().is_empty());
}

#[test]
fn a_blob_written_under_another_id_is_store_write() {
    let source = FakeSource::empty();
    let mut backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    backend.wrong_oid = true;
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(4),
        &mut writer,
    );
    assert!(
        matches!(&result, Err(CommitError::Write(detail)) if detail.contains("was planned")),
        "{result:?}"
    );
    assert!(backend.publications.borrow().is_empty());
}

#[test]
fn every_publication_failure_but_a_moved_root_is_store_write_without_retry() {
    for answer in [
        Publication::Failed("could not publish the state root: denied".into()),
        Publication::LockBusy("could not publish the state root: busy".into()),
        Publication::Uncertain("lost contact".into()),
    ] {
        let source = FakeSource::empty();
        let backend = FakeBackend::answering(std::slice::from_ref(&answer));
        let clock = FakeClock::new();
        let mut writer = Writer::new(false);
        let result = commit(
            &source,
            &backend,
            &clock,
            RetryPolicy::REPLAN,
            SplitMix64::new(5),
            &mut writer,
        );
        let (Publication::Failed(detail)
        | Publication::LockBusy(detail)
        | Publication::Uncertain(detail)) = answer
        else {
            unreachable!()
        };
        assert_eq!(result, Err(CommitError::Write(detail)));
        assert_eq!(backend.publications.borrow().len(), 1);
        assert!(clock.pauses().is_empty());
    }
}

#[test]
fn a_refusal_writes_and_publishes_nothing() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(true);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(6),
        &mut writer,
    );
    assert_eq!(result, Ok(Committed::Refused(1)));
    assert!(backend.writes.borrow().is_empty());
    assert!(backend.publications.borrow().is_empty());
    assert_eq!(writer.events, ["AfterRead", "plan at 1000001"]);
}

#[test]
fn an_unreadable_root_is_store_read_before_planning() {
    let mut source = FakeSource::empty();
    source.snapshot = Err(ReadError::Corrupt("missing object".into()));
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(7),
        &mut writer,
    );
    assert_eq!(
        result,
        Err(CommitError::Read(ReadError::Corrupt(
            "missing object".into()
        )))
    );
    assert_eq!(writer.plans, 0);
    assert!(backend.publications.borrow().is_empty());
}

#[test]
fn a_root_that_breaks_an_invariant_is_store_read_before_planning() {
    // A lock whose path has no `paths/` entry: the path index is broken.
    let record = b"schema: git-locks/1\njob: a\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a-a\npaths:\nx\n";
    assert_eq!(FORMATS[0], "sha1");
    let mut source = FakeSource::empty();
    source.snapshot = Ok(snapshot(FORMATS[0], &[("jobs/a", record.as_slice())]));
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(8),
        &mut writer,
    );
    assert!(
        matches!(result, Err(CommitError::Read(ReadError::Relation(_)))),
        "{result:?}"
    );
    assert_eq!(writer.plans, 0);
    assert!(backend.writes.borrow().is_empty());
}

#[test]
fn a_hash_git_cannot_compute_is_store_read_and_writes_nothing() {
    let mut source = FakeSource::empty();
    source.hash_fails = true;
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(9),
        &mut writer,
    );
    assert_eq!(
        result,
        Err(CommitError::Read(ReadError::Operational(
            "could not hash an object".into()
        )))
    );
    assert!(backend.writes.borrow().is_empty());
    assert!(backend.publications.borrow().is_empty());
}

#[test]
fn stored_paths_hash_in_one_batch_per_invocation_before_the_read_gate() {
    let mut source = FakeSource::empty();
    source.snapshot = Ok(one_lock());
    let backend = FakeBackend::answering(&[mismatch(), Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(10),
        &mut writer,
    );
    assert!(
        matches!(result, Ok(Committed::Published { .. })),
        "{result:?}"
    );
    // Two attempts read the same root; its paths are hashed once, together.
    assert_eq!(*source.reads.borrow(), 2);
    assert_eq!(
        *source.batches.borrow(),
        [vec!["x".to_owned(), "y/".to_owned()]]
    );
    // Only the writer's own inputs, one per distinct record, hash singly.
    assert_eq!(
        *source.singles.borrow(),
        [b"record 1\n".to_vec(), b"record 2\n".to_vec()]
    );
}

#[test]
fn a_path_batch_git_cannot_hash_is_store_read_before_the_read_gate() {
    let mut source = FakeSource::empty();
    source.snapshot = Ok(one_lock());
    source.batch_fails = true;
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(11),
        &mut writer,
    );
    assert_eq!(
        result,
        Err(CommitError::Read(ReadError::Operational(
            "cannot create temporary path-hashing storage".into()
        )))
    );
    assert!(writer.events.is_empty(), "{:?}", writer.events);
    assert!(backend.writes.borrow().is_empty());
}

/// An in-memory authority, with immutable snapshots and blobs that outlive
/// publication attempts. The comparison can be disabled only by a calibration.
struct MemoryAuthority {
    roots: RefCell<Vec<Snapshot>>,
    blobs: RefCell<BTreeMap<String, Vec<u8>>>,
    comparisons: RefCell<Vec<Option<String>>>,
    compare_expected: bool,
}

impl MemoryAuthority {
    fn new(compare_expected: bool) -> Self {
        Self {
            roots: RefCell::new(vec![Snapshot::default()]),
            blobs: RefCell::new(BTreeMap::new()),
            comparisons: RefCell::new(Vec::new()),
            compare_expected,
        }
    }

    fn current(&self) -> Snapshot {
        self.roots
            .borrow()
            .last()
            .expect("initial snapshot")
            .clone()
    }
}

impl Source for MemoryAuthority {
    fn read_state(&self) -> Result<Snapshot, ReadError> {
        Ok(self.current())
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        Ok(blob_oid("sha1", bytes))
    }

    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        paths
            .iter()
            .map(|path| self.hash(path.as_bytes()))
            .collect()
    }
}

impl Backend for MemoryAuthority {
    fn write_blob(&self, bytes: &[u8], _deadline: Option<Instant>) -> Result<String, WriteError> {
        let oid = blob_oid("sha1", bytes);
        self.blobs.borrow_mut().insert(oid.clone(), bytes.to_vec());
        Ok(oid)
    }

    fn publish(
        &self,
        expected: Option<&str>,
        edits: &[Edit],
        _deadline: Option<Instant>,
    ) -> Publication {
        self.comparisons
            .borrow_mut()
            .push(expected.map(str::to_owned));
        let mut roots = self.roots.borrow_mut();
        let current = roots.last().expect("initial snapshot");
        if self.compare_expected && current.root.as_deref() != expected {
            return Publication::RootMismatch("the competing writer moved the root".into());
        }
        // Like Git's adapter, construct the tree as a successor to the observed
        // root. A blind write publishes that stale successor rather than a
        // merge of the competing writer's tree and this writer's edits.
        let observed = roots
            .iter()
            .find(|root| root.root.as_deref() == expected)
            .expect("the writer observed an existing snapshot");
        let mut entries: BTreeMap<_, _> = observed
            .entries
            .iter()
            .map(|entry| (entry.name.clone(), entry.clone()))
            .collect();
        for edit in edits {
            match edit {
                Edit::Put { path, blob } => {
                    let name = path.as_bytes().to_vec();
                    entries.insert(
                        name.clone(),
                        git_locks_core::Entry {
                            mode: "100644".into(),
                            kind: "blob".into(),
                            oid: blob.clone(),
                            name,
                        },
                    );
                }
                Edit::Delete { path } => {
                    entries.remove(path.as_bytes());
                }
            }
        }
        let root = format!("{:040x}", roots.len());
        let entries: Vec<_> = entries.into_values().collect();
        let blobs = self.blobs.borrow();
        let used = entries
            .iter()
            .map(|entry| (entry.oid.clone(), blobs[&entry.oid].clone()))
            .collect();
        roots.push(Snapshot {
            root: Some(root.clone()),
            entries,
            blobs: used,
        });
        Publication::Published(root)
    }
}

struct ClaimAtGate<F> {
    request: git_locks_core::ClaimRequest,
    competitor: Option<F>,
}

impl<F: FnOnce()> Planner for ClaimAtGate<F> {
    type Value = git_locks_core::Decision;
    type Error = git_locks_core::PlanError;

    fn now(&mut self) -> Result<u64, Self::Error> {
        Ok(100)
    }

    fn paths(&self) -> Vec<String> {
        self.request.paths.clone()
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Self::Value>, Self::Error> {
        let mut planned = git_locks_core::plan_claim(state, &self.request, now, hash)?;
        let value = planned.decisions.pop().expect("one claim");
        Ok(match value {
            git_locks_core::Decision::Refused(_) => Pass::Refused(value),
            git_locks_core::Decision::Granted(_) => Pass::Publish {
                plan: planned.plan,
                blobs: planned.blobs,
                value,
            },
        })
    }

    fn gate(&mut self, gate: Gate) {
        if gate == Gate::BeforeCommit
            && let Some(compete) = self.competitor.take()
        {
            compete();
        }
    }
}

fn claim_request(job: &str, holder: &str, path: &str) -> git_locks_core::ClaimRequest {
    git_locks_core::ClaimRequest {
        job: job.into(),
        holder: holder.into(),
        expires: 105,
        parent: None,
        note: None,
        acquisition: format!("{job}-{holder}"),
        paths: vec![path.into()],
    }
}

fn claim_through_commit(
    authority: &MemoryAuthority,
    clock: &FakeClock,
    request: git_locks_core::ClaimRequest,
    competitor: impl FnOnce(),
) -> Committed<git_locks_core::Decision> {
    commit(
        authority,
        authority,
        clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(1),
        &mut ClaimAtGate {
            request,
            competitor: Some(competitor),
        },
    )
    .expect("the claim reaches a decision")
}

fn root_conflict_witness(compare_expected: bool) {
    let authority = MemoryAuthority::new(compare_expected);
    let clock = FakeClock::new();
    let winning = RefCell::new(None);
    let stale = claim_through_commit(&authority, &clock, claim_request("a", "alice", "x"), || {
        let competitor =
            claim_through_commit(&authority, &clock, claim_request("b", "bob", "x"), || {});
        assert!(matches!(competitor, Committed::Published { .. }));
        *winning.borrow_mut() = Some(authority.current());
    });
    assert_eq!(
        authority.current(),
        winning.into_inner().expect("winning root"),
        "the stale writer must leave the competing root unchanged"
    );
    assert!(matches!(
        stale,
        Committed::Refused(git_locks_core::Decision::Refused(_))
    ));
}

#[test]
fn parity_conflicting_stale_writer_preserves_the_competing_root() {
    root_conflict_witness(false);
}
