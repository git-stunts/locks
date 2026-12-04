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
//! `sweep` removes every expired job with its descendants in one root update
//! and prints one `swept` line per expired family, exit 0; a job that was
//! expired at its first read and is gone or replaced in the root it finally
//! plans against is reported `skipped` on stderr, as `cmd_sweep` reports a
//! lock changed underneath.

use std::collections::BTreeMap;
use std::path::PathBuf;

use git_locks_core::{
    CommitError, Committed, ExtendDecision, ExtendRequest, Gate, GitCli, LifecycleError, Pass,
    Plan, Planner, Random, Record, ReleaseDecision, ReleaseRequest, RetryPolicy, SplitMix64, State,
    Store, SystemClock, commit, is_live, plan_extend, plan_release, plan_sweep,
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

/// The lifecycle writer: one command, planned at each attempt's clock.
struct Writer<'r> {
    command: Lifecycle<'r>,
    environment: &'r Environment,
    /// `sweep`: the expired jobs of the first attempt's root with their
    /// record IDs, which `cmd_sweep` lists once; one gone or replaced by
    /// the root a later attempt plans against is reported `skipped`.
    listed: Option<Vec<(String, String)>>,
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
                let planned = plan_sweep(state, now, hash)?;
                let listed = listed.get_or_insert_with(|| expired_jobs(state, now));
                let mut lines: Vec<(&str, Stream, String)> = planned
                    .swept
                    .iter()
                    .map(|swept| {
                        (
                            swept.job.as_str(),
                            Stream::Stdout,
                            format!(
                                "{{\"event\":\"swept\",\"job\":{},\"holder\":{},\"expires\":{}{}}}",
                                json_string(&swept.job),
                                json_string(&swept.holder),
                                swept.expires,
                                cascaded(&swept.cascaded)
                            ),
                        )
                    })
                    .collect();
                for (job, record) in listed.iter() {
                    if job_record(state, job) != Some(record.as_str()) {
                        lines.push((
                            job,
                            Stream::Stderr,
                            format!(
                                "{{\"event\":\"skipped\",\"job\":{},\"reason\":\"changed underneath\"}}",
                                json_string(job)
                            ),
                        ));
                    }
                }
                lines.sort_by(|left, right| left.0.cmp(right.0));
                let lines = lines
                    .into_iter()
                    .map(|(_, stream, line)| (stream, line))
                    .collect();
                Ok(outcome(planned.plan, lines))
            }
        }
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
fn expired_jobs(state: &State, now: u64) -> Vec<(String, String)> {
    state
        .entries
        .iter()
        .filter(|entry| entry.name.starts_with(b"jobs/"))
        .filter_map(|entry| match &entry.record {
            Record::Lock(lock) if !is_live(lock.expires(), now) => {
                Some((lock.job().to_owned(), lock.raw().oid().to_owned()))
            }
            _ => None,
        })
        .collect()
}

/// The object ID of `job`'s record in `state`, if it has one.
fn job_record<'s>(state: &'s State, job: &str) -> Option<&'s str> {
    state.entries.iter().find_map(|entry| {
        let name = entry.name.strip_prefix(b"jobs/")?;
        match &entry.record {
            Record::Lock(lock) if name == job.as_bytes() => Some(lock.raw().oid()),
            _ => None,
        }
    })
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
fn release_line(decision: &ReleaseDecision) -> String {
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
