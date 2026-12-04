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
//! `sem acquire --wait` with a positive wait is refused before the store is
//! selected (git-stunts/locks#14 owns waiting).

use std::path::PathBuf;

use git_locks_core::{
    CommitError, Committed, Gate, GitCli, Pass, Planner, Random, RetryPolicy, SemAcquire, SemClaim,
    SemCreate, SemDecision, SemPlanError, SemPlanned, SemRefusal, SemRelease, SemView, SlotGrant,
    SplitMix64, State, Store, SystemClock, commit, plan_sem_acquire, plan_sem_create,
    plan_sem_delete, plan_sem_release, remaining, view_sem,
};

use crate::claim::{new_acquisition, test_gate};
use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::grammar::{INTEGER_MAX, past_range};
use crate::parse::Semaphore;
use crate::text::json_string;

/// Run `request` against `store`.
pub(crate) fn run(request: &Semaphore, environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let backend = GitCli::new(&store);
    let mut writer = Writer {
        request,
        environment,
        random: SplitMix64::from_entropy(),
    };
    let seed = writer.random.next_u64();
    let outcome = commit(
        &store,
        &backend,
        &SystemClock,
        RetryPolicy::REPLAN,
        SplitMix64::new(seed),
        &mut writer,
    );
    match outcome {
        Ok(Committed::Published { value, .. } | Committed::Refused(value)) => value,
        Err(CommitError::Read(error)) => Decision::error(Reason::StoreRead, &error.to_string()),
        Err(CommitError::Write(detail)) => Decision::error(Reason::StoreWrite, &detail),
        Err(CommitError::Plan(decision)) => decision,
        Err(CommitError::Transaction(detail)) => Decision {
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

/// The `sem` writer: one request, planned at each attempt's clock.
struct Writer<'r> {
    request: &'r Semaphore,
    environment: &'r Environment,
    random: SplitMix64,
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
fn refused(refusal: &SemRefusal) -> Decision {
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
fn acquired_line(grant: &SlotGrant) -> String {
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
