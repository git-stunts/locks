//! `sem create`, `acquire`, `release`, `show`, `list` and `delete`: the
//! semaphore planners' decisions published through the crate's one retry
//! loop, printed as `cmd_sem` (`lib/170-semaphores.sh`) prints them.
//!
//! Each attempt reads one root and the lease clock afresh, checks the root's
//! whole-store invariants, and asks the planner for a decision against it;
//! `acquire` computes its expiry and draws a new acquisition ID, and every
//! writer a new generation token (`gen_blob`: the clock, the process ID and
//! two 15-bit draws), each attempt. `show` and `list` take the same read and
//! checks and publish nothing. A capacity, `exists`, `live` or `missing`
//! refusal is one line on stderr, exit 1; a release with no slot, or whose
//! guard does not match the slot, is a `nothing` line on stdout, exit 0.
//! `sem acquire` reads the root once before admission, as `main` does, then
//! runs its passes through the crate's one acquire-and-wait loop
//! ([`acquire_and_wait`], git-stunts/locks#14) under the `--wait` deadline,
//! with the 10-second budget on every Git call the backend makes to publish.
//! The snapshot read and the planner's hashing of new record bytes are not
//! yet bounded, as in the reference.

use std::path::PathBuf;
use std::sync::Arc;

use git_locks_core::{
    ClockFault, CommitError, Committed, Deadlined, GIT_BUDGET, Gate, GitCli, Pass, PassEnd,
    Planner, PublicationWatch, Random, RetryPolicy, SemAcquire, SemClaim, SemCreate, SemDecision,
    SemPlanError, SemPlanned, SemRefusal, SemRelease, SemView, SlotGrant, SplitMix64, State,
    Stopped, Store, SystemClock, Waited, acquire_and_wait, commit, plan_sem_acquire,
    plan_sem_create, plan_sem_delete, plan_sem_release, remaining, view_sem,
};

use crate::claim::{Traced, new_acquisition, test_gate};
use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::grammar::{INTEGER_MAX, past_range};
use crate::parse::Semaphore;
use crate::text::json_string;

/// Run `request` against `store`, which store selection has validated.
pub(crate) fn run(request: &Semaphore, environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned()).selected();
    let mut writer = Writer {
        request,
        environment,
        random: SplitMix64::from_entropy(),
        attempted_acquisition: None,
    };
    if let Semaphore::Acquire { wait, .. } = request {
        return acquire(store, &mut writer, *wait);
    }
    let source = Traced::for_semaphore(&store, environment);
    let backend = GitCli::new(&store);
    let seed = writer.random.next_u64();
    let outcome = commit(
        &source,
        &backend,
        &SystemClock,
        RetryPolicy::REPLAN,
        SplitMix64::new(seed),
        &mut writer,
    );
    match outcome {
        Ok(Committed::Published { value, .. } | Committed::Refused(value)) => value,
        Err(error) => failure(error),
    }
}

/// The decision a commit error prints.
fn failure(error: CommitError<Decision>) -> Decision {
    match error {
        CommitError::Read(error) => Decision::reference_store_read(&error),
        CommitError::Write(detail) => Decision::error(Reason::StoreWrite, &detail),
        CommitError::Plan(decision) => decision,
        CommitError::Transaction(detail) => Decision {
            lines: vec![(
                Stream::Stderr,
                format!(
                    "{{\"event\":\"refused\",\"reason\":\"transaction\",\"detail\":{}}}",
                    json_string(&detail)
                ),
            )],
            exit: 1,
        },
    }
}

/// `sem acquire [--wait N]`: one read before admission, as `main` takes
/// one for every command but `with`, then the passes of the crate's one
/// acquire-and-wait loop, `acquire_and_wait`, as the reference's
/// `sem_acquire_with_wait` does. Each snapshot, hash and publication Git
/// call has the 10-second budget. An uncertain publication reports the
/// attempted slot's acquisition ID for guarded release.
fn acquire(store: Store, writer: &mut Writer<'_>, wait: u64) -> Decision {
    let environment = writer.environment;
    let monotonic = environment::monotonic(environment);
    let store = store.with_read_budget(GIT_BUDGET, Arc::clone(&monotonic));
    let source = Traced::for_semaphore(&store, environment);
    let backend = GitCli::new(&store)
        .with_clock(Arc::clone(&monotonic))
        .with_budget(GIT_BUDGET);
    let mut read = ReadOnce(writer);
    let seed = read.0.random.next_u64();
    if let Err(error) = commit(
        &source,
        &backend,
        &*monotonic,
        RetryPolicy::REPLAN,
        SplitMix64::new(seed),
        &mut read,
    ) {
        return failure(error);
    }
    // Bash prepares the acquire scratch directory after the initial read,
    // before asking whether the semaphore exists or admission is possible.
    if let Err(error) = store.check_scratch_space() {
        return Decision::error(
            Reason::Failed,
            &format!("cannot create a temporary directory: {error}"),
        );
    }
    let mut clock = environment::wait_clock(environment);
    let waited = acquire_and_wait(wait, &mut *clock, &*monotonic, |deadline| {
        let seed = writer.random.next_u64();
        let mut gated = Deadlined::new(&mut *writer, deadline);
        let watched = PublicationWatch::new(&backend);
        let outcome = commit(
            &source,
            &watched,
            &*monotonic,
            RetryPolicy::REPLAN,
            SplitMix64::new(seed),
            &mut gated,
        );
        match outcome {
            Ok(Committed::Published { value, .. }) => PassEnd::Admitted(value),
            Ok(Committed::Refused(value)) => PassEnd::Refused(value),
            Err(CommitError::Transaction(detail)) => {
                PassEnd::Refused(failure(CommitError::Transaction(detail)))
            }
            // Unreachable: only a pass after the first is stopped, and the
            // wait loop then reports the refusal of the pass before it.
            Err(CommitError::Plan(Stopped::Deadline)) => PassEnd::Failed(Decision::error(
                Reason::Failed,
                "the admission deadline stopped a replan",
            )),
            Err(CommitError::Plan(Stopped::Writer(decision))) => PassEnd::Failed(decision),
            Err(CommitError::Read(error)) => PassEnd::Failed(failure(CommitError::Read(error))),
            Err(CommitError::Write(mut detail)) => {
                if watched.was_uncertain()
                    && let Some(acquisition) = &writer.attempted_acquisition
                {
                    detail.push_str("; attempted acquisition ID: ");
                    detail.push_str(acquisition);
                }
                PassEnd::Failed(Decision::error(Reason::StoreWrite, &detail))
            }
        }
    });
    match waited {
        Waited::Admitted(decision) | Waited::Refused(decision) | Waited::Failed(decision) => {
            decision
        }
        Waited::Clock(ClockFault::Backwards) => {
            let which = if environment.get("GIT_LOCKS_CLOCK").is_some() {
                "test"
            } else {
                "system"
            };
            Decision::error(
                Reason::Clock,
                &format!("{which} clock moved backwards while waiting"),
            )
        }
        Waited::Clock(ClockFault::Unreadable(detail)) => Decision::error(Reason::Clock, &detail),
        Waited::Clock(ClockFault::Range(at)) => {
            Decision::error(Reason::Usage, &past_range("--wait", "deadline", at))
        }
    }
}

/// The read `main` takes before a command starts: one root, its checks and
/// the read gate, deciding nothing.
struct ReadOnce<'w, 'r>(&'w mut Writer<'r>);

impl Planner for ReadOnce<'_, '_> {
    type Value = ();
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        self.0.now()
    }

    fn plan(
        &mut self,
        _state: &State,
        _now: u64,
        _hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<()>, Decision> {
        Ok(Pass::Refused(()))
    }

    fn gate(&mut self, gate: Gate) {
        self.0.gate(gate);
    }
}

/// The `sem` writer: one request, planned at each attempt's clock.
struct Writer<'r> {
    request: &'r Semaphore,
    environment: &'r Environment,
    random: SplitMix64,
    /// The slot ID from the latest plan, which may be retained on refresh.
    attempted_acquisition: Option<String>,
}

impl Writer<'_> {
    /// The token `gen_blob` writes after `generation `.
    fn generation(&mut self, now: u64) -> String {
        let first = self.random.next_u64() % 32_768;
        let second = self.random.next_u64() % 32_768;
        format!("{now} {} {first}{second}", std::process::id())
    }

    fn decide(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Decision>, SemPlanError> {
        let planned = match self.request {
            Semaphore::Create { name, capacity } => {
                let request = SemCreate {
                    semaphore: name.clone(),
                    capacity: *capacity,
                    generation: self.generation(now),
                };
                plan_sem_create(state, &request, now, hash)?
            }
            Semaphore::Acquire {
                name,
                job,
                holder,
                ttl,
                ..
            } => {
                let request = SemAcquire {
                    job: job.clone(),
                    holder: holder.clone(),
                    expires: now + ttl,
                    acquisition: new_acquisition(&mut self.random, now),
                    semaphores: vec![SemClaim {
                        semaphore: name.clone(),
                        count: None,
                    }],
                    generation: self.generation(now),
                };
                plan_sem_acquire(state, &request, now, hash)?
            }
            Semaphore::Release { name, guard } => {
                let request = SemRelease {
                    semaphore: name.clone(),
                    job: guard.job.clone(),
                    record: guard.record.clone(),
                    acquisition: guard.acquisition.clone(),
                    generation: self.generation(now),
                };
                plan_sem_release(state, &request, now, hash)?
            }
            Semaphore::Delete { name } => plan_sem_delete(state, name, now)?,
            Semaphore::Show { name } => {
                let decision = match view_sem(state, name, now)? {
                    Some(view) => Decision::output(show_line(&view, now)),
                    None => refused(&SemRefusal::Missing {
                        semaphore: name.clone(),
                    }),
                };
                return Ok(Pass::Refused(decision));
            }
            Semaphore::List => {
                let mut lines = Vec::new();
                for name in semaphore_names(state) {
                    if let Some(view) = view_sem(state, name, now)? {
                        lines.push((Stream::Stdout, show_line(&view, now)));
                    }
                }
                return Ok(Pass::Refused(Decision { lines, exit: 0 }));
            }
        };
        self.attempted_acquisition = match &planned.decision {
            SemDecision::Acquired(grants) => grants.first().map(|grant| grant.acquisition.clone()),
            _ => None,
        };
        Ok(publication(planned))
    }
}

impl Planner for Writer<'_> {
    type Value = Decision;
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        environment::clocks(self.environment).map(|clocks| clocks.lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Decision>, Decision> {
        if let Semaphore::Acquire { ttl, .. } = self.request
            && *ttl > INTEGER_MAX - now
        {
            return Err(Decision::error(
                Reason::Usage,
                &past_range("--ttl", "expiry", now),
            ));
        }
        self.decide(state, now, hash).map_err(|error| {
            let reason = match error {
                SemPlanError::EmptyAcquisition | SemPlanError::InvalidName(_) => Reason::Usage,
                // A root that passed the relation checks has no overflow.
                SemPlanError::Overflow(_) => Reason::StoreRead,
                _ => Reason::Failed,
            };
            Decision::error(reason, &error.to_string())
        })
    }

    fn gate(&mut self, gate: Gate) {
        let name = match gate {
            Gate::AfterRead => "GIT_LOCKS_PAUSE_AFTER_READ",
            Gate::BeforeCommit => "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
        };
        test_gate(self.environment, name);
    }
}

/// Publish a decision that changes the semaphore; print any other as is.
fn publication(planned: SemPlanned) -> Pass<Decision> {
    let line = match &planned.decision {
        SemDecision::Created {
            semaphore,
            capacity,
        } => format!(
            "{{\"event\":\"created\",\"semaphore\":{},\"capacity\":{capacity}}}",
            json_string(semaphore)
        ),
        SemDecision::Acquired(grants) => grants
            .iter()
            .map(acquired_line)
            .collect::<Vec<_>>()
            .join("\n"),
        SemDecision::Released {
            semaphore,
            job,
            live,
            capacity,
        } => format!(
            "{{\"event\":\"released\",\"semaphore\":{},\"job\":{},\"live\":{live},\"capacity\":{capacity}}}",
            json_string(semaphore),
            json_string(job)
        ),
        SemDecision::Deleted { semaphore } => format!(
            "{{\"event\":\"deleted\",\"semaphore\":{}}}",
            json_string(semaphore)
        ),
        SemDecision::Nothing {
            semaphore,
            job,
            superseded,
        } => {
            return Pass::Refused(Decision::output(format!(
                "{{\"event\":\"nothing\",\"semaphore\":{},\"job\":{}{}}}",
                json_string(semaphore),
                json_string(job),
                if *superseded {
                    ",\"reason\":\"superseded\""
                } else {
                    ""
                }
            )));
        }
        SemDecision::Refused(refusal) => return Pass::Refused(refused(refusal)),
    };
    Pass::Publish {
        plan: planned.plan,
        blobs: planned.blobs,
        value: Decision::output(line),
    }
}

/// A refusal line of `sem_missing` or `sem_refusal` on stderr, exit 1.
pub(crate) fn refused(refusal: &SemRefusal) -> Decision {
    let line = match refusal {
        SemRefusal::Missing { semaphore } => format!(
            "{{\"event\":\"missing\",\"semaphore\":{}}}",
            json_string(semaphore)
        ),
        SemRefusal::Exists { semaphore } => format!(
            "{{\"event\":\"refused\",\"reason\":\"exists\",\"semaphore\":{}}}",
            json_string(semaphore)
        ),
        SemRefusal::Capacity {
            semaphore,
            capacity,
            live,
        } => format!(
            "{{\"event\":\"refused\",\"reason\":\"capacity\",\"semaphore\":{},\"capacity\":{capacity},\"live\":{live}}}",
            json_string(semaphore)
        ),
        SemRefusal::Live { semaphore, live } => format!(
            "{{\"event\":\"refused\",\"reason\":\"live\",\"semaphore\":{},\"live\":{live}}}",
            json_string(semaphore)
        ),
    };
    Decision {
        lines: vec![(Stream::Stderr, line)],
        exit: 1,
    }
}

/// `,"count":<n>` for a slot record that holds more than one slot.
fn count_field(count: u64) -> String {
    if count == 1 {
        String::new()
    } else {
        format!(",\"count\":{count}")
    }
}

/// The `acquired` line `plan_sem_acquire` builds.
pub(crate) fn acquired_line(grant: &SlotGrant) -> String {
    format!(
        "{{\"event\":\"acquired\",\"semaphore\":{},\"job\":{},\"holder\":{},\"claimed\":{},\"expires\":{},\"live\":{},\"capacity\":{},\"record\":{},\"acquisition\":{}{}}}",
        json_string(&grant.semaphore),
        json_string(&grant.job),
        json_string(&grant.holder),
        grant.claimed,
        grant.expires,
        grant.live,
        grant.capacity,
        json_string(&grant.record),
        json_string(&grant.acquisition),
        count_field(grant.count),
    )
}

/// The line `sem_show_line` prints at `now`.
fn show_line(view: &SemView, now: u64) -> String {
    let slots: Vec<String> = view
        .slots
        .iter()
        .map(|slot| {
            format!(
                "{{\"job\":{},\"holder\":{},\"claimed\":{},\"expires\":{},\"remaining\":{},\"record\":{},\"acquisition\":{}{}}}",
                json_string(&slot.job),
                json_string(&slot.holder),
                slot.claimed,
                slot.expires,
                remaining(slot.expires, now),
                json_string(&slot.record),
                json_string(&slot.acquisition),
                count_field(slot.count),
            )
        })
        .collect();
    format!(
        "{{\"semaphore\":{},\"capacity\":{},\"live\":{},\"slots\":[{}]}}",
        json_string(&view.semaphore),
        view.capacity,
        view.live,
        slots.join(",")
    )
}

/// The names of `state`'s semaphores in entry order: each `sem/<name>/meta`
/// entry, where `<name>` holds no `/` (so a slot of a job named `meta` is
/// not one), as `sem list` selects them.
fn semaphore_names(state: &State) -> Vec<&str> {
    state
        .entries
        .iter()
        .filter_map(|entry| {
            let rest = entry.name.strip_prefix(b"sem/")?;
            let name = rest.strip_suffix(b"/meta")?;
            if name.is_empty() || name.contains(&b'/') {
                return None;
            }
            std::str::from_utf8(name).ok()
        })
        .collect()
}
