//! Semantic witnesses corresponding to the guarded parity schedules (#446).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::Instant;

use super::FakeClock;
use super::support::objects::{blob_oid, snapshot};
use git_locks_core::{
    AdmissionRefusal, AdmissionRequest, AdmitError, Admitted, Backend, ClaimRequest, ClockFault,
    Committed, Decision, Edit, Entry, ExtendDecision, ExtendRequest, Gate, Lease, ParentDetail,
    Pass, PlanError, Planner, Publication, ReadError, Refusal, Refused, ReleaseDecision,
    ReleaseRequest, RenewalRefusal, RetryPolicy, SemClaim, SemRefusal, Snapshot, Source,
    SplitMix64, State, WaitClock, WriteError, admit, commit, decode, plan_claim, plan_extend,
    plan_release, release, validate_relations,
};

/// An in-memory authority, with immutable snapshots and blobs that outlive
/// publication attempts. The comparison can be disabled only by a calibration.
struct MemoryAuthority {
    roots: RefCell<Vec<Snapshot>>,
    blobs: RefCell<BTreeMap<String, Vec<u8>>>,
    comparisons: RefCell<Vec<Option<String>>>,
    compare_expected: bool,
    hide_next_receipt: Cell<bool>,
}

impl MemoryAuthority {
    fn new(compare_expected: bool) -> Self {
        Self::seeded(Snapshot::default(), compare_expected)
    }

    fn seeded(snapshot: Snapshot, compare_expected: bool) -> Self {
        Self {
            blobs: RefCell::new(snapshot.blobs.clone()),
            roots: RefCell::new(vec![snapshot]),
            comparisons: RefCell::new(Vec::new()),
            compare_expected,
            hide_next_receipt: Cell::new(false),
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
                        Entry {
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
        if self.hide_next_receipt.replace(false) {
            Publication::Uncertain("publication committed before the receipt arrived".into())
        } else {
            Publication::Published(root)
        }
    }
}

struct ClaimAtGate<F> {
    request: ClaimRequest,
    now: u64,
    competitor: Option<F>,
}

impl<F: FnOnce()> Planner for ClaimAtGate<F> {
    type Value = Decision;
    type Error = PlanError;

    fn now(&mut self) -> Result<u64, Self::Error> {
        Ok(self.now)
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
        let mut planned = plan_claim(state, &self.request, now, hash)?;
        let value = planned.decisions.pop().expect("one claim");
        Ok(match value {
            Decision::Refused(_) => Pass::Refused(value),
            Decision::Granted(_) => Pass::Publish {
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

fn claim_request(job: &str, holder: &str, path: &str) -> ClaimRequest {
    ClaimRequest {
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
    request: ClaimRequest,
    now: u64,
    competitor: impl FnOnce(),
) -> Committed<Decision> {
    commit(
        authority,
        authority,
        clock,
        RetryPolicy::REPLAN,
        SplitMix64::new(1),
        &mut ClaimAtGate {
            request,
            now,
            competitor: Some(competitor),
        },
    )
    .expect("the claim reaches a decision")
}

fn root_conflict_witness(compare_expected: bool) {
    let authority = MemoryAuthority::new(compare_expected);
    let clock = FakeClock::new();
    let winning = RefCell::new(None);
    let stale = claim_through_commit(
        &authority,
        &clock,
        claim_request("a", "alice", "x"),
        100,
        || {
            let competitor = claim_through_commit(
                &authority,
                &clock,
                claim_request("b", "bob", "x"),
                100,
                || {},
            );
            assert!(matches!(competitor, Committed::Published { .. }));
            *winning.borrow_mut() = Some(authority.current());
        },
    );
    assert_eq!(
        authority.current(),
        winning.into_inner().expect("winning root"),
        "the stale writer must leave the competing root unchanged"
    );
    assert!(matches!(stale, Committed::Refused(Decision::Refused(_))));
}

#[test]
fn parity_conflicting_stale_writer_preserves_the_competing_root() {
    root_conflict_witness(true);
}

// The same assertions must reject a blind write. The expected message proves
// that the competing authority was overwritten before the fixture failed.
#[test]
#[should_panic(expected = "the stale writer must leave the competing root unchanged")]
fn parity_conflicting_stale_writer_calibrates_the_expected_root_guard() {
    root_conflict_witness(false);
}

fn record_bytes<'a>(snapshot: &'a Snapshot, name: &str) -> Option<&'a [u8]> {
    snapshot
        .entries
        .iter()
        .find(|entry| entry.name == name.as_bytes())
        .map(|entry| snapshot.blobs[&entry.oid].as_slice())
}

fn assert_healthy(snapshot: &Snapshot, now: u64) {
    let state = decode(snapshot).expect("published entries are decodable");
    validate_relations(&state, now, |path| blob_oid("sha1", path.as_bytes()))
        .expect("published tree has sound relations");
}

#[test]
fn parity_disjoint_stale_writer_replans_without_losing_the_winner() {
    let authority = MemoryAuthority::new(true);
    let clock = FakeClock::new();
    let winning = RefCell::new(None);
    let stale = claim_through_commit(
        &authority,
        &clock,
        claim_request("a", "alice", "x"),
        100,
        || {
            assert!(matches!(
                claim_through_commit(
                    &authority,
                    &clock,
                    claim_request("b", "bob", "y"),
                    100,
                    || {}
                ),
                Committed::Published { .. }
            ));
            *winning.borrow_mut() = Some(authority.current());
        },
    );
    assert!(matches!(stale, Committed::Published { .. }));
    let winning = winning.into_inner().expect("winning root");
    let final_root = authority.current();
    assert_ne!(final_root.root, winning.root);
    assert_eq!(
        *authority.comparisons.borrow(),
        [None, None, winning.root.clone()]
    );
    assert!(record_bytes(&final_root, "jobs/a").is_some());
    for name in [
        "jobs/b".to_owned(),
        format!("paths/{}", blob_oid("sha1", b"y")),
    ] {
        assert!(record_bytes(&winning, &name).is_some());
        assert_eq!(
            record_bytes(&final_root, &name),
            record_bytes(&winning, &name)
        );
    }
    assert_healthy(&final_root, 100);
}

#[test]
fn parity_family_race_rechecks_both_winning_orders() {
    for child_wins in [true, false] {
        let authority = MemoryAuthority::new(true);
        let clock = FakeClock::new();
        let parent = claim_request("P", "alice", "p");
        assert!(matches!(
            claim_through_commit(&authority, &clock, parent, 100, || {}),
            Committed::Published { .. }
        ));
        let mut child = claim_request("C", "alice", "c");
        child.parent = Some("P".into());
        let replacement = claim_request("P", "bob", "p");
        let (stale, winner, job, detail) = if child_wins {
            (replacement, child, "P", ParentDetail::Descendants)
        } else {
            (child, replacement, "C", ParentDetail::Holder)
        };
        let winning = RefCell::new(None);
        let result = claim_through_commit(&authority, &clock, stale, 100, || {
            assert!(matches!(
                claim_through_commit(&authority, &clock, winner, 100, || {}),
                Committed::Published { .. }
            ));
            *winning.borrow_mut() = Some(authority.current());
        });
        assert_eq!(
            result,
            Committed::Refused(Decision::Refused(vec![Refusal::Parent {
                job: job.into(),
                parent: "P".into(),
                detail,
            }]))
        );
        let after = authority.current();
        assert_eq!(after, winning.into_inner().expect("winning root"));
        assert_eq!(record_bytes(&after, "jobs/C").is_some(), child_wins);
        let parent = std::str::from_utf8(record_bytes(&after, "jobs/P").expect("parent"))
            .expect("a parent record is text");
        let acquisition = if child_wins { "P-alice" } else { "P-bob" };
        assert!(
            parent
                .lines()
                .any(|line| line == format!("acquisition: {acquisition}"))
        );
        assert_healthy(&after, 100);
    }
}

#[test]
fn parity_stale_acquisition_cannot_release_or_extend_its_replacement() {
    let authority = MemoryAuthority::new(true);
    let clock = FakeClock::new();
    let old = claim_request("w", "alice", "x");
    let extend = ExtendRequest {
        job: old.job.clone(),
        ttl: 10,
        acquisition: Some(old.acquisition.clone()),
    };
    let old_acquisition = old.acquisition.clone();
    assert!(matches!(
        claim_through_commit(&authority, &clock, old, 100, || {}),
        Committed::Published { .. }
    ));
    let hash = |bytes: &[u8]| blob_oid("sha1", bytes);
    let at_expiry = plan_extend(
        &decode(&authority.current()).expect("original"),
        &extend,
        105,
        hash,
    )
    .expect("an expiry decision");
    assert_eq!(
        at_expiry.decision,
        ExtendDecision::Refused {
            job: "w".into(),
            reason: RenewalRefusal::Expired
        }
    );
    assert!(at_expiry.plan.transitions().next().is_none());

    let mut replacement = claim_request("w", "bob", "x");
    replacement.expires = 110;
    assert!(matches!(
        claim_through_commit(&authority, &clock, replacement, 105, || {}),
        Committed::Published { .. }
    ));
    let before = authority.current();
    let state = decode(&before).expect("replacement");
    let released = plan_release(
        &state,
        &[ReleaseRequest {
            job: "w".into(),
            record: None,
            acquisition: Some(old_acquisition),
        }],
        hash,
    )
    .expect("a release decision");
    assert_eq!(
        released.decisions,
        [ReleaseDecision::Nothing {
            job: "w".into(),
            superseded: true
        }]
    );
    assert!(released.plan.transitions().next().is_none());
    let extended = plan_extend(&state, &extend, 105, hash).expect("an extend decision");
    assert_eq!(
        extended.decision,
        ExtendDecision::Refused {
            job: "w".into(),
            reason: RenewalRefusal::Superseded
        }
    );
    assert!(extended.plan.transitions().next().is_none());
    assert!(extended.blobs.is_empty());
    assert_eq!(authority.current(), before);
    assert_healthy(&before, 105);
}

/// The scripted wall clock is constant within one pass; a wait advances it
/// directly. The lease clock and generation belong to the same test pass.
struct WaitAt(u64);

impl WaitClock for WaitAt {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        Ok(self.0)
    }

    fn pause(&mut self, _from: u64, target: u64) -> Result<(), ClockFault> {
        self.0 = target;
        Ok(())
    }
}

struct LeaseAt<F>(u64, F);

impl<F: FnMut(Gate)> Lease for LeaseAt<F> {
    fn now(&mut self) -> Result<u64, String> {
        Ok(self.0)
    }

    fn generation(&mut self, now: u64) -> String {
        format!("generation-{now}")
    }

    fn gate(&mut self, gate: Gate) {
        (self.1)(gate);
    }
}

fn sem_store() -> MemoryAuthority {
    MemoryAuthority::seeded(
        snapshot(
            "sha1",
            &[
                (
                    "sem/gpu/meta",
                    b"schema: git-locks-sem/1\nsemaphore: gpu\ncapacity: 2\ncreated: 100\n",
                ),
                ("sem/gpu/gen", b"initial-gpu"),
                (
                    "sem/aux/meta",
                    b"schema: git-locks-sem/1\nsemaphore: aux\ncapacity: 1\ncreated: 100\n",
                ),
                ("sem/aux/gen", b"initial-aux"),
            ],
        ),
        true,
    )
}

fn admission(job: &str, paths: &[&str], semaphores: &[(&str, u64)]) -> AdmissionRequest {
    AdmissionRequest {
        job: job.into(),
        holder: job.into(),
        ttl: 5,
        parent: None,
        note: None,
        acquisition: format!("{job}-acquisition"),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        semaphores: semaphores
            .iter()
            .map(|(name, count)| SemClaim {
                semaphore: (*name).into(),
                count: Some(*count),
            })
            .collect(),
    }
}

#[test]
fn parity_weighted_admission_loses_atomically_to_late_capacity() {
    let authority = sem_store();
    let clock = FakeClock::new();
    let mut competing = None;
    let result = admit(
        &authority,
        &authority,
        &mut WaitAt(100),
        &clock,
        &mut LeaseAt(100, |gate| {
            if gate == Gate::AfterRead && competing.is_none() {
                let occupied = admit(
                    &authority,
                    &authority,
                    &mut WaitAt(100),
                    &clock,
                    &mut LeaseAt(100, |_| {}),
                    &admission("blocker", &[], &[("aux", 1)]),
                    0,
                )
                .expect("competitor admitted");
                assert!(matches!(occupied, Admitted::Published { .. }));
                competing = Some(authority.current());
            }
        }),
        &admission("w", &["x"], &[("gpu", 2), ("aux", 1)]),
        0,
    )
    .expect("an admission decision");
    assert_eq!(
        result,
        Admitted::Refused(Refused::Admission(AdmissionRefusal::Semaphore(
            SemRefusal::Capacity {
                semaphore: "aux".into(),
                capacity: 1,
                live: 1
            },
        )))
    );
    let after = authority.current();
    assert_eq!(after, competing.expect("competing root"));
    assert!(record_bytes(&after, "jobs/w").is_none());
    assert!(record_bytes(&after, "sem/gpu/slots/w").is_none());
    assert_healthy(&after, 100);
}

#[test]
fn parity_lost_admission_receipt_can_be_cleaned_up_by_original_identity() {
    let authority = sem_store();
    let clock = FakeClock::new();
    let request = admission("w", &["x"], &[("gpu", 1)]);
    authority.hide_next_receipt.set(true);
    let outcome = admit(
        &authority,
        &authority,
        &mut WaitAt(100),
        &clock,
        &mut LeaseAt(100, |_| {}),
        &request,
        0,
    );
    assert!(matches!(
        outcome,
        Err(AdmitError::Write {
            uncertain: true,
            ..
        })
    ));
    let unknown_root = authority.current();
    assert!(record_bytes(&unknown_root, "jobs/w").is_some());
    assert!(record_bytes(&unknown_root, "sem/gpu/slots/w").is_some());

    let cleanup = release(
        &authority,
        &authority,
        &clock,
        &mut LeaseAt(101, |_| {}),
        &request.claimant(),
    )
    .expect("clean up by the attempted acquisition");
    assert!(cleanup.losses.is_empty());
    assert!(cleanup.root.is_some());
    let final_root = authority.current();
    assert!(record_bytes(&final_root, "jobs/w").is_none());
    assert!(record_bytes(&final_root, "sem/gpu/slots/w").is_none());
    assert_ne!(
        record_bytes(&unknown_root, "sem/gpu/gen"),
        record_bytes(&final_root, "sem/gpu/gen")
    );
    assert_healthy(&final_root, 101);
}

#[test]
fn parity_cleanup_retries_and_leaves_unrelated_authority_alone() {
    let authority = sem_store();
    let clock = FakeClock::new();
    let request = admission("w", &["x"], &[("gpu", 1)]);
    assert!(matches!(
        admit(
            &authority,
            &authority,
            &mut WaitAt(100),
            &clock,
            &mut LeaseAt(100, |_| {}),
            &request,
            0
        ),
        Ok(Admitted::Published { .. })
    ));
    let mut competing = None;
    let cleanup = release(
        &authority,
        &authority,
        &clock,
        &mut LeaseAt(101, |gate| {
            if gate == Gate::BeforeCommit && competing.is_none() {
                assert!(matches!(
                    claim_through_commit(
                        &authority,
                        &clock,
                        claim_request("other", "bob", "y"),
                        101,
                        || {}
                    ),
                    Committed::Published { .. }
                ));
                competing = Some(authority.current());
            }
        }),
        &request.claimant(),
    )
    .expect("guarded cleanup");
    assert!(cleanup.root.is_some());
    assert!(cleanup.losses.is_empty());
    let competing = competing.expect("competing root");
    let after = authority.current();
    for name in [
        "jobs/other".into(),
        format!("paths/{}", blob_oid("sha1", b"y")),
    ] {
        assert!(record_bytes(&competing, &name).is_some());
        assert_eq!(record_bytes(&after, &name), record_bytes(&competing, &name));
    }
    assert!(record_bytes(&after, "jobs/w").is_none());
    assert!(record_bytes(&after, "sem/gpu/slots/w").is_none());
    assert_ne!(
        record_bytes(&after, "sem/gpu/gen"),
        record_bytes(&competing, "sem/gpu/gen")
    );
    assert_eq!(clock.pauses().len(), 1, "the stale cleanup must replan");
    assert_healthy(&after, 101);
}
