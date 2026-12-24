//! The one publication retry loop (git-stunts/locks#150) on a fake store, a
//! fake backend and a fake clock: a moved root is re-read and replanned, at
//! most 200 attempts in all, ending in a `transaction` refusal with Git's
//! words; a refused blob or publication is `store-write` after one attempt;
//! an unreadable root, a broken invariant or a failed hash is `store-read`
//! before anything is written; a refusal writes nothing; and a plan whose
//! publication gate is reached after its writer's deadline is never published
//! (git-stunts/locks#305). No test sleeps.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use git_locks_core::{
    AdmissionRequest, Admitted, After, Backend, Claimant, Clock, ClockFault, CommitError,
    Committed, Edit, Gate, Lease, Pass, Plan, Planner, Publication, ReadError, Renewed,
    RetryPolicy, Snapshot, Source, SplitMix64, State, WaitClock, WriteError, admit, commit, renew,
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
    deadlines: RefCell<Vec<Option<Instant>>>,
}

impl FakeBackend {
    fn answering(answers: &[Publication]) -> Self {
        Self {
            write: Ok(()),
            wrong_oid: false,
            answers: RefCell::new(answers.iter().cloned().collect()),
            writes: RefCell::new(Vec::new()),
            publications: RefCell::new(Vec::new()),
            deadlines: RefCell::new(Vec::new()),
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
        deadline: Option<Instant>,
    ) -> Publication {
        self.publications
            .borrow_mut()
            .push((expected.map(str::to_owned), edits.to_vec()));
        self.deadlines.borrow_mut().push(deadline);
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
fn admission_batches_requested_paths_and_prefixes_with_stored_paths() {
    struct Fixed;

    impl WaitClock for Fixed {
        fn sample(&mut self) -> Result<u64, ClockFault> {
            Ok(100)
        }

        fn pause(&mut self, _from: u64, _target: u64) -> Result<(), ClockFault> {
            panic!("immediate admission should not pause")
        }
    }

    impl Lease for Fixed {
        fn now(&mut self) -> Result<u64, String> {
            Ok(100)
        }

        fn generation(&mut self, _now: u64) -> String {
            "admission-token".into()
        }
    }

    let mut source = FakeSource::empty();
    source.snapshot = Ok(one_lock());
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let request = AdmissionRequest {
        job: "wrapper".into(),
        holder: "alice".into(),
        ttl: 60,
        parent: None,
        note: None,
        acquisition: "wrapper-acquisition".into(),
        paths: vec!["new/a.md".into(), "new/b.md".into()],
        semaphores: Vec::new(),
    };
    let result = admit(
        &source,
        &backend,
        &mut Fixed,
        &FakeClock::new(),
        &mut Fixed,
        &request,
        0,
    );
    assert!(
        matches!(result, Ok(Admitted::Published { .. })),
        "{result:?}"
    );
    assert_eq!(
        *source.batches.borrow(),
        [vec!["x", "y/", "new/", "new/a.md", "new/b.md"]]
    );
    for key in ["new/", "new/a.md", "new/b.md"] {
        assert!(
            !source
                .singles
                .borrow()
                .iter()
                .any(|bytes| bytes == key.as_bytes()),
            "{key}"
        );
    }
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

/// A [`Writer`] with a deadline on `clock`, one second after the clock's
/// start. At its first publication gate the clock moves on by `stall`, as a
/// process paused between planning and publication would see it. When
/// `heeds`, it refuses once the deadline has passed, as the renewal writer
/// does (git-stunts/locks#305).
struct Deadlined<'c> {
    writer: Writer,
    clock: &'c FakeClock,
    deadline: Instant,
    stall: Option<Duration>,
    heeds: bool,
    extend_on_reread: bool,
}

impl<'c> Deadlined<'c> {
    fn new(clock: &'c FakeClock, stall: Duration, heeds: bool) -> Self {
        Self {
            writer: Writer::new(false),
            clock,
            deadline: clock.now() + Duration::from_secs(1),
            stall: Some(stall),
            heeds,
            extend_on_reread: false,
        }
    }
}

impl Planner for Deadlined<'_> {
    type Value = usize;
    type Error = String;

    fn now(&mut self) -> Result<u64, String> {
        self.writer.now()
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<usize>, String> {
        if self.extend_on_reread && self.stall.is_none() {
            self.deadline = self.clock.now() + Duration::from_secs(1);
        }
        if self.heeds && self.clock.now() >= self.deadline {
            self.writer.events.push(format!("late at {now}"));
            return Ok(Pass::Refused(0));
        }
        self.writer.plan(state, now, hash)
    }

    fn gate(&mut self, gate: Gate) {
        self.writer.gate(gate);
        if gate == Gate::BeforeCommit
            && let Some(stall) = self.stall.take()
        {
            self.clock.sleep(stall);
        }
    }

    fn deadline(&self) -> Option<Instant> {
        Some(self.deadline)
    }
}

#[test]
fn a_publication_gate_reached_after_the_deadline_publishes_nothing_and_rereads() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let clock = FakeClock::new();
    let mut writer = Deadlined::new(&clock, Duration::from_secs(1), true);
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(12),
        &mut writer,
    );
    assert_eq!(result, Ok(Committed::Refused(0)));
    assert!(backend.publications.borrow().is_empty());
    assert_eq!(*source.reads.borrow(), 2);
    assert_eq!(
        writer.writer.events,
        [
            "AfterRead",
            "plan at 1000001",
            "BeforeCommit",
            "AfterRead",
            "late at 1000002",
        ]
    );
}

#[test]
fn renewal_cannot_publish_after_a_shortened_lease_expires() {
    renewal_at_expiry(Gate::BeforeCommit, true, 2);
}

#[test]
fn renewal_cannot_publish_after_the_lease_clock_steps_past_expiry() {
    renewal_at_expiry(Gate::BeforeCommit, false, 2);
}

#[test]
fn renewal_cannot_start_with_only_the_fractional_lease_second_remaining() {
    renewal_at_expiry(Gate::BeforeCommit, false, 1);
}

#[test]
fn renewal_classifies_a_member_expiring_during_planning_as_lost() {
    renewal_at_expiry(Gate::AfterRead, true, 2);
}

fn renewal_at_expiry(advance_at: Gate, advance_monotonic: bool, step: u64) {
    struct LeaseAtGate<'a> {
        clock: &'a FakeClock,
        advance_at: Gate,
        wall: u64,
        step: u64,
        advance_monotonic: bool,
    }

    impl Lease for LeaseAtGate<'_> {
        fn now(&mut self) -> Result<u64, String> {
            Ok(self.wall)
        }

        fn generation(&mut self, _now: u64) -> String {
            unreachable!("renewal preserves the acquisition and generation")
        }

        fn gate(&mut self, gate: Gate) {
            if gate == self.advance_at {
                self.wall += self.step;
                if self.advance_monotonic {
                    self.clock.sleep(Duration::from_secs(self.step));
                }
            }
        }
    }

    // The wrapper's original deadline is five seconds away, but a manual
    // extend has set this acquisition's stored expiry to two seconds away.
    let source = FakeSource {
        snapshot: Ok(one_lock()),
        ..FakeSource::empty()
    };
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let clock = FakeClock::new();
    let claimant = Claimant {
        job: "a".into(),
        acquisition: "a-a".into(),
        paths: true,
        semaphores: Vec::new(),
    };
    let result = renew(
        &source,
        &backend,
        &clock,
        &mut LeaseAtGate {
            clock: &clock,
            advance_at,
            wall: 1_999_998,
            advance_monotonic,
            step,
        },
        &claimant,
        9,
        clock.now() + Duration::from_secs(5),
    );

    assert!(
        backend.publications.borrow().is_empty(),
        "published after the stored expiry: {result:?}"
    );
    if step == 1 {
        assert!(matches!(result, Ok(Renewed::Late)));
    } else {
        assert!(
            matches!(result, Ok(Renewed::Lost(losses)) if losses.len() == 1 && losses[0].semaphore.is_none() && losses[0].reason.as_str() == "expired")
        );
    }
    assert_eq!(*source.reads.borrow(), 2);
}

#[test]
fn a_writer_that_asks_again_after_its_deadline_is_store_write_and_publishes_nothing() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let clock = FakeClock::new();
    let mut writer = Deadlined::new(&clock, Duration::from_secs(1), false);
    writer.extend_on_reread = true;
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(13),
        &mut writer,
    );
    assert_eq!(
        result,
        Err(CommitError::Write(
            "the deadline passed before the state root could be published".into()
        ))
    );
    assert!(backend.publications.borrow().is_empty());
    assert_eq!(*source.reads.borrow(), 2);
}

#[test]
fn a_publication_gate_reached_in_time_publishes_under_the_writers_deadline() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let clock = FakeClock::new();
    let mut writer = Deadlined::new(&clock, Duration::from_millis(999), true);
    let deadline = writer.deadline;
    let result = commit(
        &source,
        &backend,
        &clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(14),
        &mut writer,
    );
    assert_eq!(
        result,
        Ok(Committed::Published {
            root: "r".into(),
            value: 1
        })
    );
    assert_eq!(*backend.deadlines.borrow(), [Some(deadline)]);
}

#[test]
fn a_writer_without_a_deadline_publishes_without_one() {
    let source = FakeSource::empty();
    let backend = FakeBackend::answering(&[Publication::Published("r".into())]);
    let mut writer = Writer::new(false);
    let result = commit(
        &source,
        &backend,
        &FakeClock::new(),
        RetryPolicy::REPLAN,
        SplitMix64::new(15),
        &mut writer,
    );
    assert!(
        matches!(result, Ok(Committed::Published { .. })),
        "{result:?}"
    );
    assert_eq!(*backend.deadlines.borrow(), [None]);
}

#[path = "support/parity_commit.rs"]
mod parity;

#[test]
fn supervised_renewal_reports_the_last_of_two_hundred_lost_comparisons() {
    use git_locks_core::{AdmitError, Claimant, Lease, renew};

    struct FixedLease;
    impl Lease for FixedLease {
        fn now(&mut self) -> Result<u64, String> {
            Ok(1_999_970) // room to attempt publication and still extend with a 60-second TTL
        }

        fn generation(&mut self, _: u64) -> String {
            unreachable!("renewing a path needs no semaphore generation")
        }
    }

    let source = FakeSource {
        snapshot: Ok(one_lock()),
        ..FakeSource::empty()
    };
    let answers: Vec<_> = (1..=200)
        .map(|attempt| Publication::RootMismatch(format!("root moved on attempt {attempt}")))
        .collect();
    let backend = FakeBackend::answering(&answers);
    let clock = FakeClock::new();
    let claimant = Claimant {
        job: "a".into(),
        acquisition: "a-a".into(),
        paths: true,
        semaphores: Vec::new(),
    };
    let result = renew(
        &source,
        &backend,
        &clock,
        &mut FixedLease,
        &claimant,
        60,
        clock.now() + Duration::from_mins(1),
    );
    assert_eq!(
        result,
        Err(AdmitError::Transaction("root moved on attempt 200".into()))
    );
    assert_eq!(backend.publications.borrow().len(), 200);
    assert_eq!(*source.reads.borrow(), 200);
    assert_eq!(clock.pauses().len(), 199);
}
