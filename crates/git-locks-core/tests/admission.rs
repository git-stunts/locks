//! The admission API (git-stunts/locks#14) against real stores that the
//! Bash reference prepares and inspects: paths and weighted slots of several
//! semaphores admitted in one publication, `active` and capacity refusals
//! that leave no record, reverification that returns a handle only while
//! every member is owned and live, supervised renewal (git-stunts/locks#78)
//! that moves every member in one publication and never shortens a lease,
//! cleanup that keeps a replacement acquisition, and concurrent waiters on a capacity-1 semaphore that never
//! overlap in any published root. Every clock is fake or fixed
//! (`GIT_LOCKS_NOW`); no test sleeps or measures time.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use git_locks_core::{
    AdmissionRefusal, AdmissionRequest, Admitted, Claimant, Clock, ClockFault, GIT_BUDGET, GitCli,
    Lease, Loss, LossReason, Refused, Renewed, Reverified, SemClaim, SemRefusal, Store, WaitClock,
    admit, release, renew, reverify,
};

/// The lease clock of every step.
const NOW: u64 = 1_000_000;

/// The parent's environment minus every `GIT_*` variable and `HOME`.
fn base_environment() -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_") && name != "HOME")
        .collect();
    environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
    environment.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    environment.push(("LC_ALL".into(), "C".into()));
    environment
}

/// A subject repository and its store under a private directory, removed
/// when dropped.
struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run(command: &mut Command) -> Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run a command")
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = fs::canonicalize(std::env::temp_dir()).expect("resolve the temporary directory");
        let root = base.join(format!(
            "git-locks-admission-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("subject")).expect("create the subject");
        fs::create_dir_all(root.join("tmp")).expect("create the scratch directory");
        let fixture = Self { root };
        let init = fixture.git(&["init", "-q", "-b", "main"], &fixture.subject());
        assert!(init.status.success(), "{init:?}");
        fixture
    }

    fn subject(&self) -> PathBuf {
        self.root.join("subject")
    }

    fn store_path(&self) -> PathBuf {
        self.root.join("store")
    }

    fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment = base_environment();
        environment.push(("TMPDIR".into(), self.root.join("tmp").into_os_string()));
        environment
    }

    fn git(&self, args: &[&str], cwd: &Path) -> Output {
        run(Command::new("git")
            .env_clear()
            .envs(self.environment())
            .args(args)
            .current_dir(cwd))
    }

    /// `bin/git-locks ARGS` at the lease clock; it must succeed.
    fn reference(&self, args: &[&str]) -> String {
        let output = run(Command::new("bash")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/git-locks"))
            .env_clear()
            .envs(self.environment())
            .env("GIT_LOCKS_TEST_HOOKS", "1")
            .env("GIT_LOCKS_NOW", NOW.to_string())
            .env("GIT_LOCKS_STORE", self.store_path())
            .args(args)
            .current_dir(self.subject()));
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    }

    fn store(&self) -> Store {
        Store::with_environment(self.store_path(), self.environment())
    }

    fn store_git(&self, args: &[&str]) -> Output {
        let store = self.store_path();
        let mut full = vec!["--git-dir", store.to_str().expect("UTF-8")];
        full.extend_from_slice(args);
        self.git(&full, &self.root)
    }

    /// The object ID `refs/locks/state` names.
    fn root_oid(&self) -> String {
        let output = self.store_git(&["rev-parse", "refs/locks/state"]);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// The entry names of a root.
    fn entries_of(&self, root: &str) -> Vec<String> {
        let output = self.store_git(&["ls-tree", "-r", "--name-only", root]);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn entries(&self) -> Vec<String> {
        self.entries_of(&self.root_oid())
    }

    /// The entries that belong to `job`: its path record and its slots.
    fn of_job(&self, job: &str) -> Vec<String> {
        let slot = format!("/slots/{job}");
        self.entries()
            .into_iter()
            .filter(|entry| *entry == format!("jobs/{job}") || entry.ends_with(&slot))
            .collect()
    }
}

/// A fixed lease clock with fresh generation tokens.
struct FixedLease(String, u64);

impl FixedLease {
    fn new(tag: &str) -> Self {
        Self(tag.to_owned(), 0)
    }
}

impl Lease for FixedLease {
    fn now(&mut self) -> Result<u64, String> {
        Ok(NOW)
    }

    fn generation(&mut self, now: u64) -> String {
        self.1 += 1;
        format!("{now} {} {}", self.0, self.1)
    }
}

/// A waiting clock that never moves and pauses at once: a wait it runs ends
/// only by admission.
struct Still;

impl WaitClock for Still {
    fn sample(&mut self) -> Result<u64, ClockFault> {
        Ok(100)
    }

    fn pause(&mut self, _from: u64, _target: u64) -> Result<(), ClockFault> {
        Ok(())
    }
}

/// A monotonic clock that moves only when a retry pauses on it.
struct Paused {
    base: Instant,
    elapsed: Mutex<Duration>,
}

impl Paused {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            elapsed: Mutex::new(Duration::ZERO),
        }
    }
}

impl Clock for Paused {
    fn now(&self) -> Instant {
        self.base + *self.elapsed.lock().expect("elapsed")
    }

    fn sleep(&self, duration: Duration) {
        *self.elapsed.lock().expect("elapsed") += duration;
    }
}

fn request(job: &str, paths: &[&str], semaphores: &[(&str, Option<u64>)]) -> AdmissionRequest {
    AdmissionRequest {
        job: job.to_owned(),
        holder: "alice".to_owned(),
        ttl: 60,
        parent: None,
        note: None,
        acquisition: format!("{NOW}-00001-{job}"),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        semaphores: semaphores
            .iter()
            .map(|(semaphore, count)| SemClaim {
                semaphore: (*semaphore).to_owned(),
                count: *count,
            })
            .collect(),
    }
}

fn admit_once(fixture: &Fixture, request: &AdmissionRequest, wait: u64) -> Admitted {
    let store = fixture.store();
    let backend = GitCli::new(&store).with_budget(GIT_BUDGET);
    admit(
        &store,
        &backend,
        &mut Still,
        &Paused::new(),
        &mut FixedLease::new(&request.job),
        request,
        wait,
    )
    .expect("admission ends without an error")
}

#[test]
fn paths_with_a_full_semaphore_are_refused_and_leave_no_record_of_the_job() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"]);
    fixture.reference(&["sem", "acquire", "gpu", "--job", "other", "--holder", "o"]);
    let before = fixture.root_oid();
    let admitted = admit_once(&fixture, &request("w", &["x.md"], &[("gpu", None)]), 0);
    assert_eq!(
        admitted,
        Admitted::Refused(Refused::Admission(AdmissionRefusal::Semaphore(
            SemRefusal::Capacity {
                semaphore: "gpu".into(),
                capacity: 1,
                live: 1
            }
        )))
    );
    assert_eq!(fixture.root_oid(), before);
    assert!(fixture.of_job("w").is_empty(), "{:?}", fixture.entries());
}

/// Paths and weighted slots of two semaphores are published in one root,
/// reverified as owned, and released together, leaving the reference a
/// healthy store.
#[test]
fn every_member_is_admitted_in_one_publication_and_released_together() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "a", "--capacity", "3"]);
    fixture.reference(&["sem", "create", "b", "--capacity", "1"]);
    let before = fixture.root_oid();
    let wanted = request("w", &["x.md", "docs/"], &[("a", Some(2)), ("b", None)]);
    let Admitted::Published { root, paths, slots } = admit_once(&fixture, &wanted, 0) else {
        panic!("the admission was refused");
    };
    assert_eq!(fixture.root_oid(), root);
    let grant = paths.expect("a path grant");
    assert_eq!(grant.acquisition, wanted.acquisition);
    assert_eq!(
        slots
            .iter()
            .map(|slot| (
                slot.semaphore.as_str(),
                slot.count,
                slot.acquisition.as_str()
            ))
            .collect::<Vec<_>>(),
        [
            ("a", 2, wanted.acquisition.as_str()),
            ("b", 1, wanted.acquisition.as_str())
        ]
    );
    // One publication: the root before admission is the previous one.
    let parent = fixture.entries_of(&before);
    assert!(parent.iter().all(|entry| !entry.contains("/slots/w")));
    let mut members = fixture.of_job("w");
    members.sort();
    assert_eq!(members, ["jobs/w", "sem/a/slots/w", "sem/b/slots/w"]);
    let store = fixture.store();
    let claimant = wanted.claimant();
    let owned = match reverify(&store, &Paused::new(), &mut FixedLease::new("v"), &claimant) {
        Ok(Reverified::Owned(owned)) => owned,
        other => panic!("expected an owned handle, got {other:?}"),
    };
    let backend = GitCli::new(&store).with_budget(GIT_BUDGET);
    let released = release(
        &store,
        &backend,
        &Paused::new(),
        &mut FixedLease::new("r"),
        owned.claimant(),
    )
    .expect("release");
    assert!(released.root.is_some());
    assert!(released.losses.is_empty(), "{:?}", released.losses);
    assert!(fixture.of_job("w").is_empty(), "{:?}", fixture.entries());
    fixture.reference(&["doctor"]);
    let shown = fixture.reference(&["sem", "show", "a"]);
    assert!(shown.contains("\"live\":0"), "{shown}");
}

#[test]
fn a_live_path_record_or_slot_of_the_job_is_refused_as_active() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "a", "--capacity", "3"]);
    fixture.reference(&["claim", "--job", "w", "--holder", "h", "y.md"]);
    fixture.reference(&["sem", "acquire", "a", "--job", "v", "--holder", "h"]);
    let before = fixture.root_oid();
    assert_eq!(
        admit_once(&fixture, &request("w", &["x.md"], &[]), 0),
        Admitted::Refused(Refused::Admission(AdmissionRefusal::Active {
            semaphore: None
        }))
    );
    assert_eq!(
        admit_once(&fixture, &request("v", &[], &[("a", None)]), 0),
        Admitted::Refused(Refused::Admission(AdmissionRefusal::Active {
            semaphore: Some("a".into())
        }))
    );
    assert_eq!(fixture.root_oid(), before);
    // A live job record does not refuse a slot-only admission.
    assert!(matches!(
        admit_once(&fixture, &request("w", &[], &[("a", None)]), 0),
        Admitted::Published { .. }
    ));
}

/// A reservation released by an operator between publication and
/// reverification: no handle, and the member is reported lost.
#[test]
fn an_administrative_release_before_reverification_loses_the_member() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "a", "--capacity", "1"]);
    let wanted = request("w", &["x.md"], &[("a", None)]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    fixture.reference(&["release", "--job", "w"]);
    let store = fixture.store();
    let found = reverify(
        &store,
        &Paused::new(),
        &mut FixedLease::new("v"),
        &wanted.claimant(),
    );
    assert_eq!(
        found,
        Ok(Reverified::Lost(vec![Loss {
            semaphore: None,
            reason: LossReason::Missing
        }]))
    );
    fixture.reference(&["sem", "release", "a", "--job", "w"]);
    let found = reverify(
        &store,
        &Paused::new(),
        &mut FixedLease::new("v"),
        &wanted.claimant(),
    );
    assert_eq!(
        found,
        Ok(Reverified::Lost(vec![
            Loss {
                semaphore: None,
                reason: LossReason::Missing
            },
            Loss {
                semaphore: Some("a".into()),
                reason: LossReason::Missing
            }
        ]))
    );
}

/// Cleanup after a replacement acquisition of the same job was published
/// releases nothing: the replacement's path record and slot stay.
#[test]
fn releasing_after_a_replacement_leaves_the_replacement() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "a", "--capacity", "1"]);
    let wanted = request("w", &["x.md"], &[("a", None)]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    fixture.reference(&["release", "--job", "w"]);
    fixture.reference(&["sem", "release", "a", "--job", "w"]);
    fixture.reference(&["claim", "--job", "w", "--holder", "bob", "x.md"]);
    fixture.reference(&["sem", "acquire", "a", "--job", "w", "--holder", "bob"]);
    let replaced = fixture.root_oid();
    let store = fixture.store();
    let backend = GitCli::new(&store).with_budget(GIT_BUDGET);
    let released = release(
        &store,
        &backend,
        &Paused::new(),
        &mut FixedLease::new("r"),
        &wanted.claimant(),
    )
    .expect("release");
    assert_eq!(released.root, None);
    assert_eq!(
        released.losses,
        [
            Loss {
                semaphore: None,
                reason: LossReason::Superseded
            },
            Loss {
                semaphore: Some("a".into()),
                reason: LossReason::Superseded
            }
        ]
    );
    assert_eq!(fixture.root_oid(), replaced);
    let shown = fixture.reference(&["show", "--job", "w"]);
    assert!(shown.contains("\"holder\":\"bob\""), "{shown}");
    let slots = fixture.reference(&["sem", "show", "a"]);
    assert!(
        slots.contains("\"holder\":\"bob\"") && slots.contains("\"live\":1"),
        "{slots}"
    );
}

/// Four waiters on one capacity-1 semaphore, each releasing once admitted:
/// every waiter is admitted, and no root the store ever held has two slots.
#[test]
fn concurrent_waiters_on_a_capacity_one_semaphore_never_hold_it_together() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "s", "--capacity", "1"]);
    let logged = fixture.store_git(&["config", "core.logAllRefUpdates", "always"]);
    assert!(logged.status.success(), "{logged:?}");
    let waiters = ["w0", "w1", "w2", "w3"];
    thread::scope(|scope| {
        for job in waiters {
            let fixture = &fixture;
            scope.spawn(move || {
                let wanted = request(job, &[], &[("s", None)]);
                let store = fixture.store();
                let backend = GitCli::new(&store);
                let monotonic = Paused::new();
                let mut lease = FixedLease::new(job);
                let admitted = admit(
                    &store, &backend, &mut Still, &monotonic, &mut lease, &wanted, 1_000_000,
                )
                .expect("admission");
                assert!(
                    matches!(admitted, Admitted::Published { .. }),
                    "{job}: {admitted:?}"
                );
                let released =
                    release(&store, &backend, &monotonic, &mut lease, &wanted.claimant())
                        .expect("release");
                assert!(released.losses.is_empty(), "{job}: {:?}", released.losses);
            });
        }
    });
    let log = fs::read_to_string(fixture.store_path().join("logs/refs/locks/state"))
        .expect("the state reflog");
    let roots: Vec<&str> = log
        .lines()
        .filter_map(|line| line.split(' ').nth(1))
        .collect();
    // One admission and one release per waiter.
    assert_eq!(roots.len(), waiters.len() * 2, "{log}");
    for root in roots {
        let slots = fixture
            .entries_of(root)
            .into_iter()
            .filter(|entry| entry.starts_with("sem/s/slots/"))
            .count();
        assert!(slots <= 1, "root {root} holds {slots} slots");
    }
    assert!(
        fixture
            .entries()
            .iter()
            .all(|entry| !entry.contains("/slots/"))
    );
}

/// A lease clock the test sets for one step, with fresh generation tokens.
struct AtLease(u64, u64);

impl Lease for AtLease {
    fn now(&mut self) -> Result<u64, String> {
        Ok(self.0)
    }

    fn generation(&mut self, now: u64) -> String {
        self.1 += 1;
        format!("{now} renewal {}", self.1)
    }
}

/// How long after a still monotonic clock a cycle's deadline falls.
const LATER: Duration = Duration::from_mins(1);

/// One renewal cycle at lease clock `now` for `ttl` seconds, whose deadline
/// is `deadline` past a still monotonic clock (zero: already reached).
fn renew_at(
    fixture: &Fixture,
    claimant: &Claimant,
    now: u64,
    ttl: u64,
    deadline: Duration,
) -> Renewed {
    let store = fixture.store();
    let backend = GitCli::new(&store).with_budget(GIT_BUDGET);
    let clock = Paused::new();
    let at = clock.now() + deadline;
    renew(
        &store,
        &backend,
        &clock,
        &mut AtLease(now, 0),
        claimant,
        ttl,
        at,
    )
    .expect("the renewal cycle ends without an error")
}

/// The stored text of `entry` in `root`.
fn record_of(fixture: &Fixture, root: &str, entry: &str) -> String {
    let output = fixture.store_git(&["cat-file", "-p", &format!("{root}:{entry}")]);
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Every member of `with --renew` moves in one publication to
/// `max(current, now + ttl)`, keeping its acquisition, `claimed` value and
/// count; a cycle whose `now + ttl` is not later publishes nothing.
#[test]
fn a_renewal_moves_every_member_in_one_publication_and_never_shortens() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "a", "--capacity", "3"]);
    fixture.reference(&["sem", "create", "b", "--capacity", "1"]);
    let wanted = request("w", &["x.md"], &[("a", Some(2)), ("b", None)]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    let claimant = wanted.claimant();
    let before = fixture.root_oid();
    let Renewed::Renewed { root: Some(root) } = renew_at(&fixture, &claimant, NOW + 10, 60, LATER)
    else {
        panic!("the renewal did not publish");
    };
    assert_eq!(fixture.root_oid(), root);
    let diff = fixture.store_git(&["diff-tree", "-r", "--name-only", &before, &root]);
    assert!(diff.status.success(), "{diff:?}");
    let mut changed: Vec<String> = String::from_utf8_lossy(&diff.stdout)
        .lines()
        .filter(|entry| !entry.starts_with("paths/"))
        .map(str::to_owned)
        .collect();
    changed.sort();
    assert_eq!(changed, ["jobs/w", "sem/a/slots/w", "sem/b/slots/w"]);
    let expires = format!("\nexpires: {}\n", NOW + 70);
    for entry in ["jobs/w", "sem/a/slots/w", "sem/b/slots/w"] {
        let text = record_of(&fixture, &root, entry);
        assert!(text.contains(&expires), "{entry}: {text}");
        assert!(
            text.contains(&format!("\nclaimed: {NOW}\n")),
            "{entry}: {text}"
        );
        assert!(
            text.contains(&format!("\nacquisition: {}", wanted.acquisition)),
            "{entry}: {text}"
        );
    }
    assert!(record_of(&fixture, &root, "sem/a/slots/w").ends_with("\ncount: 2\n"));
    let old_expiry = format!("\nexpires: {}\n", NOW + 60);
    for entry in ["sem/a/slots/w", "sem/b/slots/w"] {
        let old = record_of(&fixture, &before, entry);
        assert!(old.contains(&old_expiry), "{entry}: {old}");
        assert_eq!(
            record_of(&fixture, &root, entry),
            old.replacen(&old_expiry, &expires, 1),
            "{entry}: the renewed record changes only its expiry"
        );
    }
    // An earlier lease clock would shorten the lease: nothing to extend.
    assert_eq!(
        renew_at(&fixture, &claimant, NOW + 5, 60, LATER),
        Renewed::Renewed { root: None }
    );
    assert_eq!(fixture.root_oid(), root);
    fixture.reference(&["doctor"]);
}

/// A replaced slot is a loss of the whole cycle: nothing is published, not
/// even the path record's renewal.
#[test]
fn a_renewal_after_a_replacement_is_a_loss_and_publishes_nothing() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"]);
    let wanted = request("w", &["x.md"], &[("gpu", None)]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    fixture.reference(&["sem", "release", "gpu", "--job", "w"]);
    fixture.reference(&["sem", "acquire", "gpu", "--job", "w", "--holder", "bob"]);
    let replaced = fixture.root_oid();
    assert_eq!(
        renew_at(&fixture, &wanted.claimant(), NOW + 10, 60, LATER),
        Renewed::Lost(vec![Loss {
            semaphore: Some("gpu".into()),
            reason: LossReason::Superseded
        }])
    );
    assert_eq!(fixture.root_oid(), replaced);
}

/// A member whose expiry equals the cycle's clock has expired: the cycle is
/// a loss and revives nothing.
#[test]
fn a_renewal_at_expiry_equality_is_a_loss_that_revives_nothing() {
    let fixture = Fixture::new();
    fixture.reference(&["sem", "create", "gpu", "--capacity", "1"]);
    let wanted = request("w", &["x.md"], &[("gpu", None)]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    let admitted = fixture.root_oid();
    assert_eq!(
        renew_at(&fixture, &wanted.claimant(), NOW + 60, 60, LATER),
        Renewed::Lost(vec![
            Loss {
                semaphore: None,
                reason: LossReason::Expired
            },
            Loss {
                semaphore: Some("gpu".into()),
                reason: LossReason::Expired
            }
        ])
    );
    assert_eq!(fixture.root_oid(), admitted);
}

/// A cycle that has reached its deadline publishes nothing; the root it read
/// classifies the failure, and a loss takes precedence.
#[test]
fn a_renewal_past_its_deadline_is_late_unless_it_finds_a_loss() {
    let fixture = Fixture::new();
    // The reference creates the store.
    fixture.reference(&["list"]);
    let wanted = request("w", &["x.md"], &[]);
    assert!(matches!(
        admit_once(&fixture, &wanted, 0),
        Admitted::Published { .. }
    ));
    let admitted = fixture.root_oid();
    assert_eq!(
        renew_at(&fixture, &wanted.claimant(), NOW + 10, 60, Duration::ZERO),
        Renewed::Late
    );
    assert_eq!(fixture.root_oid(), admitted);
    fixture.reference(&["release", "--job", "w"]);
    assert_eq!(
        renew_at(&fixture, &wanted.claimant(), NOW + 10, 60, Duration::ZERO),
        Renewed::Lost(vec![Loss {
            semaphore: None,
            reason: LossReason::Missing
        }])
    );
}
