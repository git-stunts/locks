//! The one acquire-and-wait loop (git-stunts/locks#14) under the admission
//! rules of `docs/decisions/reservation-lifecycle.md` (git-stunts/locks#138):
//! the first pass runs to its end, `--wait 0` is one pass, a pass starts in
//! the deadline second but never later, a replan after the first pass needs a
//! sample not past the deadline, a backward step is a clock fault, the
//! monotonic backstop ends a stalled wall clock, and a stalled publication
//! through the admission API ends at its Git budget. Every clock is fake:
//! no test sleeps or measures real time.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use git_locks_core::{
    AdmissionRefusal, AdmissionRequest, AdmitError, Admitted, Backend, Clock, ClockFault, Edit,
    GIT_BUDGET, Lease, PassEnd, Publication, ReadError, Refused, Snapshot, Source, WaitClock,
    Waited, WriteError, acquire_and_wait, admit,
};

mod support {
    pub mod objects;
}
use support::objects::{FORMATS, blob_oid, snapshot};

/// A waiting clock that reads its script in order, repeating the last
/// reading, and records each pause without waiting.
struct Script {
    readings: VecDeque<u64>,
    samples: usize,
    pauses: Vec<(u64, u64)>,
}

impl Script {
    fn new(readings: &[u64]) -> Self {
        Self {
            readings: readings.iter().copied().collect(),
            samples: 0,
            pauses: Vec::new(),
        }
    }
}

impl WaitClock for Script {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        self.samples += 1;
        if self.readings.len() > 1 {
            Ok(self.readings.pop_front().expect("a reading"))
        } else {
            Ok(*self.readings.front().expect("a reading"))
        }
    }

    fn pause(&mut self, from: u64, target: u64) -> Result<(), ClockFault> {
        self.pauses.push((from, target));
        Ok(())
    }
}

/// A monotonic clock that moves only when a test or a pause moves it.
struct Monotonic {
    base: Instant,
    elapsed: Mutex<Duration>,
}

impl Monotonic {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            elapsed: Mutex::new(Duration::ZERO),
        }
    }

    fn advance(&self, by: Duration) {
        *self.elapsed.lock().expect("elapsed") += by;
    }

    fn elapsed(&self) -> Duration {
        *self.elapsed.lock().expect("elapsed")
    }
}

impl Clock for Monotonic {
    fn now(&self) -> Instant {
        self.base + self.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        self.advance(duration);
    }
}

#[test]
fn wait_zero_runs_exactly_one_pass() {
    let mut clock = Script::new(&[100]);
    let mut passes = 0;
    let waited = acquire_and_wait(0, &mut clock, &Monotonic::new(), |_| {
        passes += 1;
        PassEnd::Refused(passes)
    });
    assert_eq!(waited, Waited::Refused(1));
    assert_eq!(passes, 1);
    assert!(clock.pauses.is_empty(), "{:?}", clock.pauses);
}

/// Golden: a holder releases during the wait; the next second's pass admits.
#[test]
fn a_release_during_the_wait_is_admitted_in_the_next_second() {
    let mut clock = Script::new(&[100, 100, 101]);
    let mut passes = 0;
    let waited = acquire_and_wait(10, &mut clock, &Monotonic::new(), |_| {
        passes += 1;
        if passes == 1 {
            PassEnd::Refused(passes)
        } else {
            PassEnd::Admitted(passes)
        }
    });
    assert_eq!(waited, Waited::Admitted(2));
    assert_eq!(clock.pauses, [(100, 101)]);
}

/// `--wait 1` at 100: a pass at 100, one more in the deadline second 101,
/// and none after it.
#[test]
fn a_pass_may_start_in_the_deadline_second_and_never_later() {
    let mut clock = Script::new(&[100, 100, 101, 101]);
    let mut passes = 0;
    let waited = acquire_and_wait(1, &mut clock, &Monotonic::new(), |_| {
        passes += 1;
        PassEnd::Refused(passes)
    });
    assert_eq!(waited, Waited::Refused(2));
    assert_eq!(clock.pauses, [(100, 101)]);
}

/// A clock that passes the deadline during a pause starts no pass after it,
/// and the refusal is the one last observed.
#[test]
fn a_clock_past_the_deadline_after_a_pause_starts_no_pass() {
    let mut clock = Script::new(&[100, 100, 111]);
    let mut passes = 0;
    let waited = acquire_and_wait(10, &mut clock, &Monotonic::new(), |_| {
        passes += 1;
        PassEnd::Refused(passes)
    });
    assert_eq!(waited, Waited::Refused(1));
    assert_eq!(passes, 1);
}

/// A backward step, seen after a refused pass or at the end of a pause, is a
/// clock fault before the next pass.
#[test]
fn a_backward_step_is_a_clock_fault_before_the_next_pass() {
    for readings in [&[100, 99][..], &[100, 100, 99]] {
        let mut clock = Script::new(readings);
        let mut passes = 0;
        let waited = acquire_and_wait(10, &mut clock, &Monotonic::new(), |_| {
            passes += 1;
            PassEnd::Refused(passes)
        });
        assert_eq!(waited, Waited::Clock(ClockFault::Backwards), "{readings:?}");
        assert_eq!(passes, 1, "{readings:?}");
    }
}

/// The first pass replans without a sample, even with the clock past the
/// deadline; a later pass stops at a replan whose sample is past it, and
/// admission ends with the previous pass's refusal, not the stopped one.
#[test]
fn only_a_pass_after_the_first_stops_at_a_replan_past_the_deadline() {
    let mut clock = Script::new(&[100, 100, 101, 102]);
    let mut passes = 0;
    let mut first_replans = Vec::new();
    let waited = acquire_and_wait(1, &mut clock, &Monotonic::new(), |deadline| {
        passes += 1;
        if passes == 1 {
            for _ in 0..3 {
                first_replans.push(deadline.replan());
            }
            return PassEnd::Refused("held at 100");
        }
        assert!(
            !deadline.replan(),
            "a replan at 102 is past the deadline 101"
        );
        PassEnd::Failed("stopped")
    });
    assert_eq!(waited, Waited::Refused("held at 100"));
    assert_eq!(first_replans, [true; 3]);
    // start, after the first pass, after the pause, before the replan.
    assert_eq!(clock.samples, 4);
}

/// A backward step seen before a replan is a clock fault.
#[test]
fn a_backward_step_before_a_replan_is_a_clock_fault() {
    let mut clock = Script::new(&[100, 100, 101, 100]);
    let mut passes = 0;
    let waited = acquire_and_wait(10, &mut clock, &Monotonic::new(), |deadline| {
        passes += 1;
        if passes > 1 && !deadline.replan() {
            return PassEnd::Failed(0);
        }
        PassEnd::Refused(passes)
    });
    assert_eq!(waited, Waited::Clock(ClockFault::Backwards));
    assert_eq!(passes, 2);
}

/// Bash keeps the start of the pass as its baseline. Rust checks each
/// sample against the immediately preceding one (#251).
#[test]
fn backwards_sample_between_replans_is_a_registered_difference() {
    let mut clock = Script::new(&[100, 100, 101, 104, 102]);
    let mut passes = 0;
    let waited = acquire_and_wait(10, &mut clock, &Monotonic::new(), |deadline| {
        passes += 1;
        if passes == 1 {
            return PassEnd::Refused("held");
        }
        assert!(deadline.replan(), "the first replan samples 104");
        assert!(!deadline.replan(), "the second replan samples 102");
        PassEnd::Failed("stopped")
    });
    assert_eq!(waited, Waited::Clock(ClockFault::Backwards));
    assert_eq!(passes, 2);

    let reference = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/160-with.sh");
    let bash = std::process::Command::new("bash")
        .args([
            "-c",
            r#"source "$1"
PASS_DEADLINE=110
PASS_PREVIOUS=101
samples=(104 102)
system_now_v() {
  printf -v "$1" '%s' "${samples[0]}"
  samples=("${samples[@]:1}")
}
clock_backwards() { exit 2; }
replan_allowed && replan_allowed"#,
            "wait-replans",
        ])
        .arg(reference)
        .output()
        .expect("run the Bash reference's replan check");
    assert!(bash.status.success(), "Bash refused a replan: {bash:?}");
}

/// A wall clock that never moves cannot hold a waiter past `wait + 1`
/// seconds of monotonic time.
#[test]
fn the_monotonic_backstop_ends_a_wait_whose_wall_clock_stalls() {
    let monotonic = Monotonic::new();
    let mut clock = Script::new(&[100]);
    let mut passes = 0;
    let waited = acquire_and_wait(2, &mut clock, &monotonic, |_| {
        passes += 1;
        monotonic.advance(Duration::from_secs(1));
        PassEnd::Refused(passes)
    });
    assert_eq!(waited, Waited::Refused(3));
    assert_eq!(monotonic.elapsed(), Duration::from_secs(3));
}

#[test]
fn a_deadline_past_the_integer_range_is_refused_before_any_pass() {
    let start = i64::MAX.unsigned_abs();
    let mut clock = Script::new(&[start]);
    let waited = acquire_and_wait(1, &mut clock, &Monotonic::new(), |_| PassEnd::Admitted(()));
    assert_eq!(waited, Waited::Clock(ClockFault::Range(start)));
}

/// A store that always holds `snapshot` and hashes in SHA-1.
struct Fixed(Snapshot);

impl Source for Fixed {
    fn read_state(&self) -> Result<Snapshot, ReadError> {
        Ok(self.0.clone())
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        Ok(blob_oid(FORMATS[0], bytes))
    }

    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        Ok(paths
            .iter()
            .map(|path| blob_oid(FORMATS[0], path.as_bytes()))
            .collect())
    }
}

/// A backend whose every publication runs for `stall` on the monotonic clock
/// and then answers `answer`.
struct Stalling<'m> {
    monotonic: &'m Monotonic,
    stall: Duration,
    answer: Publication,
    publications: RefCell<usize>,
}

impl Backend for Stalling<'_> {
    fn write_blob(&self, bytes: &[u8], _deadline: Option<Instant>) -> Result<String, WriteError> {
        Ok(blob_oid(FORMATS[0], bytes))
    }

    fn publish(&self, _: Option<&str>, _: &[Edit], _: Option<Instant>) -> Publication {
        *self.publications.borrow_mut() += 1;
        self.monotonic.advance(self.stall);
        self.answer.clone()
    }
}

/// A lease clock fixed at one second, with fresh generation tokens.
struct FixedLease(u64);

impl Lease for FixedLease {
    fn now(&mut self) -> Result<u64, String> {
        Ok(1_000_000)
    }

    fn generation(&mut self, now: u64) -> String {
        self.0 += 1;
        format!("{now} {}", self.0)
    }
}

fn request(paths: &[&str]) -> AdmissionRequest {
    AdmissionRequest {
        job: "w".into(),
        holder: "h".into(),
        ttl: 60,
        parent: None,
        note: None,
        acquisition: "1000000-00001-0000100002".into(),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        semaphores: Vec::new(),
    }
}

/// Every publication stalls until its Git budget kills it: the admission API
/// with `--wait 2` returns after that one budget, within the bound of the
/// decision (the end of the first pass or `D + 1`, plus one attempt), and
/// reports that the publication may have committed.
#[test]
fn a_stalled_publication_returns_within_the_wait_plus_one_git_budget() {
    let monotonic = Monotonic::new();
    let backend = Stalling {
        monotonic: &monotonic,
        stall: GIT_BUDGET,
        answer: Publication::Uncertain(
            "could not publish the state root: the Git call exceeded its 10-second budget and was terminated; whether it published is unknown".into(),
        ),
        publications: RefCell::new(0),
    };
    let source = Fixed(snapshot(FORMATS[0], &[]));
    let mut clock = Script::new(&[100]);
    let result = admit(
        &source,
        &backend,
        &mut clock,
        &monotonic,
        &mut FixedLease(0),
        &request(&["x.md"]),
        2,
    );
    match result {
        Err(AdmitError::Write { detail, uncertain }) => {
            assert!(uncertain);
            assert!(detail.contains("10-second budget"), "{detail}");
        }
        other => panic!("expected an uncertain store-write, got {other:?}"),
    }
    assert_eq!(*backend.publications.borrow(), 1);
    assert!(monotonic.elapsed() <= Duration::from_secs(2 + 1) + GIT_BUDGET);
}

/// `--wait 0` through the admission API is one pass of 200 publication
/// attempts that each lose the root comparison, refused as `transaction`.
#[test]
fn wait_zero_admission_makes_two_hundred_attempts_in_its_one_pass() {
    let monotonic = Monotonic::new();
    let backend = Stalling {
        monotonic: &monotonic,
        stall: Duration::ZERO,
        answer: Publication::RootMismatch(
            "fatal: cannot lock ref 'refs/locks/state': is at 1111 but expected 2222".into(),
        ),
        publications: RefCell::new(0),
    };
    let source = Fixed(snapshot(FORMATS[0], &[]));
    let mut clock = Script::new(&[100]);
    let result = admit(
        &source,
        &backend,
        &mut clock,
        &monotonic,
        &mut FixedLease(0),
        &request(&["x.md"]),
        0,
    );
    assert!(
        matches!(&result, Ok(Admitted::Refused(Refused::Transaction(detail))) if detail.contains("is at 1111")),
        "{result:?}"
    );
    assert_eq!(*backend.publications.borrow(), 200);
    assert!(clock.pauses.is_empty());
}

/// A refusal that holds on every pass is waited out to the deadline and
/// reported as the refusal; nothing is published.
#[test]
fn a_refusal_on_every_pass_ends_at_the_deadline_without_a_publication() {
    let monotonic = Monotonic::new();
    let backend = Stalling {
        monotonic: &monotonic,
        stall: Duration::ZERO,
        answer: Publication::Failed("never called".into()),
        publications: RefCell::new(0),
    };
    let held = b"schema: git-locks/1\njob: other\nholder: o\nclaimed: 1\nexpires: 2000000\nacquisition: a-other\npaths:\nx.md\n";
    let index = format!("paths/{}", blob_oid(FORMATS[0], b"x.md"));
    let source = Fixed(snapshot(
        FORMATS[0],
        &[
            ("jobs/other", held.as_slice()),
            (index.as_str(), held.as_slice()),
        ],
    ));
    let mut clock = Script::new(&[100, 100, 101, 101, 102, 102, 103]);
    let result = admit(
        &source,
        &backend,
        &mut clock,
        &monotonic,
        &mut FixedLease(0),
        &request(&["x.md"]),
        2,
    );
    assert!(
        matches!(
            &result,
            Ok(Admitted::Refused(Refused::Admission(AdmissionRefusal::Paths(refusals)))) if refusals.len() == 1
        ),
        "{result:?}"
    );
    assert_eq!(clock.pauses, [(100, 101), (101, 102)]);
    assert_eq!(*backend.publications.borrow(), 0);
}
