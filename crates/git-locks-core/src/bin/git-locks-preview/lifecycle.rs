//! `extend`, `release` and `sweep`: the lifecycle planners' decisions
//! published through the crate's one retry loop, printed as `cmd_extend`,
//! `cmd_release` and `cmd_sweep` (`lib/140-extend.sh`, `lib/110-release.sh`,
//! `lib/150-sweep.sh`) print them.
//!
//! Each attempt reads one root and the lease clock afresh, checks the root's
//! whole-store invariants, and plans against that root, so the identity
//! guards and the liveness test are evaluated against the root the
//! publication replaces. `extend` prints `extended` on stdout, or `missing`
//! or an `expired` or `superseded` refusal on stderr with exit 1. `release`
//! prints a `released` line per released job, then `nothing` lines, exit 0.
//! `sweep` lists the expired jobs of its first read once. It publishes
//! each still-matching job and its descendants separately. It skips changed
//! or contended jobs and retains earlier results if a later write fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use git_locks_core::{
    CommitError, Committed, ExtendDecision, ExtendRequest, Gate, GitCli, LifecycleError, Pass,
    Plan, Planner, Random, Record, ReleaseDecision, ReleaseRequest, RetryPolicy, SplitMix64, State,
    Store, SystemClock, commit, is_live, plan_extend, plan_release,
};

use crate::claim::{Traced, test_gate};
use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::parse::ReleaseJob;
use crate::text::json_string;

/// A lifecycle command, already parsed.
pub(crate) enum Lifecycle<'r> {
    Extend {
        job: &'r str,
        ttl: u64,
        acquisition: Option<&'r str>,
    },
    Release(&'r [ReleaseJob]),
}

/// Run `command` against `store`.
pub(crate) fn run(command: Lifecycle<'_>, environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let backend = GitCli::new(&store);
    let mut writer = Writer {
        command,
        environment,
    };
    let seed = SplitMix64::from_entropy().next_u64();
    let outcome = commit(
        &Traced::new(&store, environment),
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

fn failure(error: CommitError<Decision>) -> Decision {
    match error {
        CommitError::Read(error) => Decision::error(Reason::StoreRead, &error.to_string()),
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

/// The lifecycle writer: one command, planned at each attempt's clock.
struct Writer<'r> {
    command: Lifecycle<'r>,
    environment: &'r Environment,
}

impl Writer<'_> {
    fn decide(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Decision>, LifecycleError> {
        match &self.command {
            Lifecycle::Extend {
                job,
                ttl,
                acquisition,
            } => {
                let request = ExtendRequest {
                    job: (*job).to_owned(),
                    ttl: *ttl,
                    acquisition: acquisition.map(str::to_owned),
                };
                let planned = plan_extend(state, &request, now, hash)?;
                Ok(match planned.decision {
                    ExtendDecision::Extended { job, expires, .. } => Pass::Publish {
                        plan: planned.plan,
                        blobs: planned.blobs,
                        value: Decision::output(format!(
                            "{{\"event\":\"extended\",\"job\":{},\"expires\":{expires}}}",
                            json_string(&job)
                        )),
                    },
                    ExtendDecision::Missing { job } => Pass::Refused(refusal(format!(
                        "{{\"event\":\"missing\",\"job\":{}}}",
                        json_string(&job)
                    ))),
                    ExtendDecision::Refused { job, reason } => Pass::Refused(refusal(format!(
                        "{{\"event\":\"refused\",\"reason\":\"{}\",\"job\":{}}}",
                        reason.as_str(),
                        json_string(&job)
                    ))),
                })
            }
            Lifecycle::Release(jobs) => {
                let requests: Vec<ReleaseRequest> = jobs
                    .iter()
                    .map(|job| ReleaseRequest {
                        job: job.job.clone(),
                        record: job.record.clone(),
                        acquisition: job.acquisition.clone(),
                    })
                    .collect();
                let planned = plan_release(state, &requests, hash)?;
                let lines = planned
                    .decisions
                    .iter()
                    .map(|decision| (Stream::Stdout, release_line(decision)))
                    .collect();
                Ok(outcome(planned.plan, lines))
            }
        }
    }
}

/// One job `cmd_sweep` listed as expired: its record and the fields of its
/// `swept` line, as read once from the first attempt's root.
struct Listed {
    job: String,
    record: String,
    holder: String,
    expires: u64,
}

/// Read the listing once and drive one compare-and-swap sequence per
/// listed job. A hard failure ends the sweep after preserving earlier results.
pub(crate) fn sweep(environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let source = Traced::new(&store, environment);
    let backend = GitCli::new(&store);
    let mut random = SplitMix64::from_entropy();
    let listed = commit(
        &source,
        &backend,
        &SystemClock,
        RetryPolicy::REPLAN,
        SplitMix64::new(random.next_u64()),
        &mut SweepListing(environment),
    );
    let (now, jobs) = match listed {
        Ok(Committed::Refused(value) | Committed::Published { value, .. }) => value,
        Err(error) => return failure(error),
    };
    let mut done = BTreeSet::new();
    let mut result = Decision {
        lines: Vec::new(),
        exit: 0,
    };
    for item in &jobs {
        if done.contains(item.job.as_str()) {
            continue;
        }
        let outcome = commit(
            &source,
            &backend,
            &SystemClock,
            RetryPolicy::REPLAN,
            SplitMix64::new(random.next_u64()),
            &mut SweepJob {
                item,
                now,
                environment,
            },
        );
        match outcome {
            Ok(Committed::Published {
                value: mut descendants,
                ..
            }) => {
                descendants.retain(|job| !done.contains(job));
                done.insert(item.job.clone());
                result.lines.push((
                    Stream::Stdout,
                    format!(
                        "{{\"event\":\"swept\",\"job\":{},\"holder\":{},\"expires\":{}{}}}",
                        json_string(&item.job),
                        json_string(&item.holder),
                        item.expires,
                        cascaded(&descendants),
                    ),
                ));
                done.extend(descendants);
            }
            Ok(Committed::Refused(_)) | Err(CommitError::Transaction(_)) => result.lines.push((
                Stream::Stderr,
                format!(
                    "{{\"event\":\"skipped\",\"job\":{},\"reason\":\"changed underneath\"}}",
                    json_string(&item.job),
                ),
            )),
            Err(error) => {
                let error = failure(error);
                result.lines.extend(error.lines);
                result.exit = error.exit;
                break;
            }
        }
    }
    result
}

struct SweepListing<'e>(&'e Environment);

impl Planner for SweepListing<'_> {
    type Value = (u64, Vec<Listed>);
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        environment::clocks(self.0).map(|clocks| clocks.lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        _hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Self::Value>, Decision> {
        Ok(Pass::Refused((now, expired_jobs(state, now))))
    }

    fn gate(&mut self, gate: Gate) {
        lifecycle_gate(self.0, gate);
    }
}

struct SweepJob<'a> {
    item: &'a Listed,
    now: u64,
    environment: &'a Environment,
}

impl Planner for SweepJob<'_> {
    type Value = Vec<String>;
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        Ok(self.now)
    }

    fn plan(
        &mut self,
        state: &State,
        _now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Self::Value>, Decision> {
        let request = ReleaseRequest {
            job: self.item.job.clone(),
            record: Some(self.item.record.clone()),
            acquisition: None,
        };
        let planned =
            plan_release(state, &[request], hash).map_err(|error| plan_failure(&error))?;
        let [ReleaseDecision::Released { cascaded, .. }] = planned.decisions.as_slice() else {
            return Ok(Pass::Refused(Vec::new()));
        };
        Ok(Pass::Publish {
            plan: planned.plan,
            blobs: BTreeMap::new(),
            value: cascaded.clone(),
        })
    }

    fn gate(&mut self, gate: Gate) {
        lifecycle_gate(self.environment, gate);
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
        self.decide(state, now, hash)
            .map_err(|error| plan_failure(&error))
    }

    fn gate(&mut self, gate: Gate) {
        lifecycle_gate(self.environment, gate);
    }
}

fn plan_failure(error: &LifecycleError) -> Decision {
    let reason = match error {
        LifecycleError::Expiry { .. } => Reason::Usage,
        LifecycleError::Conflict(_) | LifecycleError::Record { .. } => Reason::Failed,
    };
    Decision::error(reason, &error.to_string())
}

fn lifecycle_gate(environment: &Environment, gate: Gate) {
    let name = match gate {
        Gate::AfterRead => "GIT_LOCKS_PAUSE_AFTER_READ",
        Gate::BeforeCommit => "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
    };
    test_gate(environment, name);
}

/// One refusal line on stderr, exit 1.
fn refusal(line: String) -> Decision {
    Decision {
        lines: vec![(Stream::Stderr, line)],
        exit: 1,
    }
}

/// `lines`, exit 0: printed at once when nothing changes, as the Bash
/// commands do without a transaction, or once `plan` is published.
fn outcome(plan: Plan, lines: Vec<(Stream, String)>) -> Pass<Decision> {
    let value = Decision { lines, exit: 0 };
    if plan.transitions().next().is_none() {
        Pass::Refused(value)
    } else {
        Pass::Publish {
            plan,
            blobs: BTreeMap::new(),
            value,
        }
    }
}

/// Every job of `state` that is not live at `now`, with its record's object
/// ID, in entry order (byte order of job): the list `cmd_sweep` reads once.
fn expired_jobs(state: &State, now: u64) -> Vec<Listed> {
    state
        .entries
        .iter()
        .filter(|entry| entry.name.starts_with(b"jobs/"))
        .filter_map(|entry| match &entry.record {
            Record::Lock(lock) if !is_live(lock.expires(), now) => Some(Listed {
                job: lock.job().to_owned(),
                record: lock.raw().oid().to_owned(),
                holder: lock.holder().to_owned(),
                expires: lock.expires(),
            }),
            _ => None,
        })
        .collect()
}

/// `,"cascaded":[...]` when `jobs` is not empty, as `json_jobs` prints it.
fn cascaded(jobs: &[String]) -> String {
    if jobs.is_empty() {
        return String::new();
    }
    let items: Vec<String> = jobs.iter().map(|job| json_string(job)).collect();
    format!(",\"cascaded\":[{}]", items.join(","))
}

/// The `released` or `nothing` line `cmd_release` prints.
pub(crate) fn release_line(decision: &ReleaseDecision) -> String {
    match decision {
        ReleaseDecision::Released {
            job,
            paths,
            cascaded: jobs,
        } => format!(
            "{{\"event\":\"released\",\"job\":{},\"paths\":{paths}{}}}",
            json_string(job),
            cascaded(jobs)
        ),
        ReleaseDecision::Nothing { job, superseded } => format!(
            "{{\"event\":\"nothing\",\"job\":{}{}}}",
            json_string(job),
            if *superseded {
                ",\"reason\":\"superseded\""
            } else {
                ""
            }
        ),
    }
}
