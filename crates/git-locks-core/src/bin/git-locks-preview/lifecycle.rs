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
//! `sweep` lists the expired jobs of its first read once, at that clock, as
//! `cmd_sweep` does; it removes each listed job whose record is unchanged with
//! its descendants, all in one root update, and prints one `swept` line per
//! swept family, exit 0. A listed job that is gone or replaced in the root it
//! finally plans against is kept and reported `skipped` on stderr, as
//! `cmd_sweep` reports a lock changed underneath.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use git_locks_core::{
    CommitError, Committed, ExtendDecision, ExtendRequest, Gate, GitCli, LifecycleError, Pass,
    Plan, Planner, Random, Record, ReleaseDecision, ReleaseRequest, RetryPolicy, SplitMix64, State,
    Store, SystemClock, commit, is_live, plan_extend, plan_release,
};

use crate::claim::test_gate;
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
    Sweep,
}

/// Run `command` against `store`.
pub(crate) fn run(command: Lifecycle<'_>, environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned());
    let backend = GitCli::new(&store);
    let mut writer = Writer {
        command,
        environment,
        listed: None,
    };
    let seed = SplitMix64::from_entropy().next_u64();
    let outcome = commit(
        &crate::claim::Traced::new(&store, environment),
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

/// The lifecycle writer: one command, planned at each attempt's clock.
struct Writer<'r> {
    command: Lifecycle<'r>,
    environment: &'r Environment,
    /// `sweep`: the expired jobs of the first attempt's root, which
    /// `cmd_sweep` lists once at one clock; every attempt sweeps only these.
    listed: Option<Vec<Listed>>,
}

impl Writer<'_> {
    fn decide(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Decision>, LifecycleError> {
        let Self {
            command, listed, ..
        } = self;
        match command {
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
            Lifecycle::Sweep => {
                let listed = listed.get_or_insert_with(|| expired_jobs(state, now));
                sweep(state, listed, hash)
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

/// Plan `sweep` of the listed jobs against `state`, as `cmd_sweep` does after
/// its one listing: each listed job, in byte order, that is not a descendant
/// of a job swept before it is terminated with its descendants when its
/// record is still the listed one, and reported `skipped` otherwise. The
/// termination is `plan_release` under a `--record` guard per job, so a gone
/// or replaced record is never deleted, and no clock is read after the
/// listing. Against the listing's own root this is the plan `plan_sweep`
/// makes.
fn sweep(
    state: &State,
    listed: &[Listed],
    hash: &dyn Fn(&[u8]) -> String,
) -> Result<Pass<Decision>, LifecycleError> {
    let requests: Vec<ReleaseRequest> = listed
        .iter()
        .map(|item| ReleaseRequest {
            job: item.job.clone(),
            record: Some(item.record.clone()),
            acquisition: None,
        })
        .collect();
    let planned = plan_release(state, &requests, hash)?;
    let released: BTreeMap<&str, &[String]> = planned
        .decisions
        .iter()
        .filter_map(|decision| match decision {
            ReleaseDecision::Released { job, cascaded, .. } => {
                Some((job.as_str(), cascaded.as_slice()))
            }
            ReleaseDecision::Nothing { .. } => None,
        })
        .collect();
    let mut done: BTreeSet<&str> = BTreeSet::new();
    let mut lines = Vec::new();
    for item in listed {
        if done.contains(item.job.as_str()) {
            continue;
        }
        let Some(descendants) = released.get(item.job.as_str()) else {
            lines.push((
                Stream::Stderr,
                format!(
                    "{{\"event\":\"skipped\",\"job\":{},\"reason\":\"changed underneath\"}}",
                    json_string(&item.job)
                ),
            ));
            continue;
        };
        let reported: Vec<String> = descendants
            .iter()
            .filter(|descendant| !done.contains(descendant.as_str()))
            .cloned()
            .collect();
        done.insert(&item.job);
        done.extend(descendants.iter().map(String::as_str));
        lines.push((
            Stream::Stdout,
            format!(
                "{{\"event\":\"swept\",\"job\":{},\"holder\":{},\"expires\":{}{}}}",
                json_string(&item.job),
                json_string(&item.holder),
                item.expires,
                cascaded(&reported)
            ),
        ));
    }
    Ok(outcome(planned.plan, lines))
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
        self.decide(state, now, hash).map_err(|error| {
            let reason = match error {
                LifecycleError::Expiry { .. } => Reason::Usage,
                LifecycleError::Conflict(_) | LifecycleError::Record { .. } => Reason::Failed,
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
