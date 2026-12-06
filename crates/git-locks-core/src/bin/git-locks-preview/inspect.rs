//! `check`, `list`, `show` and `ttl`: read-only answers from one root,
//! printed as `cmd_check` (`lib/120-check.sh`) and `cmd_list`, `cmd_show`
//! and `cmd_ttl` (`lib/130-list-show-ttl.sh`) print them.
//!
//! Each command reads one root and the lease clock once, through the crate's
//! one retry loop ([`commit`]): the root's whole-store invariants are checked
//! as for every writer, so a root a writer would refuse is `store-read`,
//! exit 2, and nothing is reported as free or held. The decision is then made
//! against that root alone and nothing is published. Liveness and the time
//! left come from the predicates module ([`is_live`], [`remaining`]) and a
//! prefix's coverage from its [`ancestors`], so expiry equality is expired
//! here as it is for every writer.
//!
//! `check` looks a path up as the reference does: its `paths/` entry, then,
//! when that is absent or expired, the first live `paths/` entry of a prefix
//! above it (shortest first), then, for a prefix, the first path under it
//! that a live job lists (jobs in byte order, paths in record order). A path
//! covered from above or below is `held` with `via`; an expired record of the
//! path itself is `expired`; anything else is `free`. Exit 1 when any path
//! is held.

use std::collections::BTreeMap;
use std::path::PathBuf;

use git_locks_core::{
    CommitError, Committed, GitCli, LockRecord, Pass, Planner, ReadError, Record, RetryPolicy,
    SplitMix64, State, Store, SystemClock, Violation, ancestors, commit, is_live, remaining,
};

use crate::claim::{Traced, test_gate};
use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::text::json_string;

/// A read-only command.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Inspect<'r> {
    /// `check <path>...`, with normalized paths.
    Check(&'r [String]),
    /// `list`.
    List,
    /// `show --job <id>`.
    Show(&'r str),
    /// `ttl --job <id>`.
    Ttl(&'r str),
}

/// Run `request` against `store`, which store selection has validated.
pub(crate) fn run(request: Inspect<'_>, environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned()).selected();
    let source = Traced::new(&store, environment);
    let backend = GitCli::new(&store);
    let mut reader = Reader {
        request,
        environment,
    };
    match commit(
        &source,
        &backend,
        &SystemClock,
        RetryPolicy::REPLAN,
        SplitMix64::new(0),
        &mut reader,
    ) {
        Ok(
            Committed::Refused(decision)
            | Committed::Published {
                value: decision, ..
            },
        )
        | Err(CommitError::Plan(decision)) => decision,
        Err(CommitError::Read(
            error @ ReadError::Relation(
                Violation::SemaphoreMeta { .. } | Violation::SemaphoreGeneration { .. },
            ),
        )) if matches!(request, Inspect::List) => Decision::reference_store_read(&error),
        Err(CommitError::Read(error)) => Decision::error(Reason::StoreRead, &error.to_string()),
        // A reader never plans a publication, so neither can happen.
        Err(CommitError::Write(detail) | CommitError::Transaction(detail)) => {
            Decision::error(Reason::StoreWrite, &detail)
        }
    }
}

/// The planner of a read: it decides at the root's clock and always refuses
/// to publish, returning its decision.
struct Reader<'r> {
    request: Inspect<'r>,
    environment: &'r Environment,
}

impl Planner for Reader<'_> {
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
        let view = View::new(state, now, hash);
        Ok(Pass::Refused(match self.request {
            Inspect::Check(paths) => view.check(paths),
            Inspect::List => Decision {
                lines: view
                    .jobs()
                    .map(|lock| (Stream::Stdout, view.lock_line(lock)))
                    .collect(),
                exit: 0,
            },
            Inspect::Show(job) => view.job(job).map_or_else(
                || missing(job),
                |lock| Decision::output(view.lock_line(lock)),
            ),
            Inspect::Ttl(job) => view.job(job).map_or_else(
                || missing(job),
                |lock| {
                    Decision::output(format!(
                        "{{\"job\":{},\"expires\":{},\"remaining\":{}}}",
                        json_string(lock.job()),
                        lock.expires(),
                        remaining(lock.expires(), now)
                    ))
                },
            ),
        }))
    }

    fn gate(&mut self, gate: git_locks_core::Gate) {
        if gate == git_locks_core::Gate::AfterRead {
            test_gate(self.environment, "GIT_LOCKS_PAUSE_AFTER_READ");
        }
    }
}

/// `missing`: one line on stderr, exit 1.
fn missing(job: &str) -> Decision {
    Decision {
        lines: vec![(
            Stream::Stderr,
            format!("{{\"event\":\"missing\",\"job\":{}}}", json_string(job)),
        )],
        exit: 1,
    }
}

/// One validated root at one clock: its lock records by entry name.
struct View<'s> {
    locks: BTreeMap<&'s [u8], &'s LockRecord>,
    now: u64,
    hash: &'s dyn Fn(&[u8]) -> String,
}

impl<'s> View<'s> {
    fn new(state: &'s State, now: u64, hash: &'s dyn Fn(&[u8]) -> String) -> Self {
        let locks = state
            .entries
            .iter()
            .filter_map(|entry| match &entry.record {
                Record::Lock(lock) => Some((entry.name.as_slice(), lock)),
                _ => None,
            })
            .collect();
        Self { locks, now, hash }
    }

    /// Every `jobs/` record, in byte order of the entry name, as `job_refs`
    /// sorts them.
    fn jobs(&self) -> impl Iterator<Item = &'s LockRecord> + '_ {
        self.locks
            .iter()
            .filter(|(name, _)| name.starts_with(b"jobs/"))
            .map(|(_, lock)| *lock)
    }

    /// The record of the `jobs/<job>` entry.
    fn job(&self, job: &str) -> Option<&'s LockRecord> {
        self.locks
            .get([b"jobs/", job.as_bytes()].concat().as_slice())
            .copied()
    }

    /// The record of `path`'s `paths/` entry, as `path_ref` names it.
    fn path(&self, path: &str) -> Option<&'s LockRecord> {
        let entry = format!("paths/{}", (self.hash)(path.as_bytes()));
        self.locks.get(entry.as_bytes()).copied()
    }

    fn live(&self, lock: &LockRecord) -> bool {
        is_live(lock.expires(), self.now)
    }

    /// `covering_v`: a live prefix above `path`, shortest first, or, for a
    /// prefix, the first path under it that a live job lists.
    fn covering(&self, path: &str) -> Option<String> {
        if let Some(prefix) =
            ancestors(path).find(|prefix| self.path(prefix).is_some_and(|lock| self.live(lock)))
        {
            return Some(prefix.to_owned());
        }
        if !path.ends_with('/') {
            return None;
        }
        self.jobs()
            .filter(|lock| self.live(lock))
            .find_map(|lock| {
                lock.paths()
                    .iter()
                    .find(|under| under.len() > path.len() && under.starts_with(path))
            })
            .cloned()
    }

    fn check(&self, paths: &[String]) -> Decision {
        let mut held = false;
        let mut lines = Vec::with_capacity(paths.len());
        for path in paths {
            let own = self.path(path);
            let via = match own {
                Some(lock) if self.live(lock) => None,
                _ => self.covering(path),
            };
            // As the reference does, a covering path's record is read
            // through its own `paths/` entry.
            let record = via.as_deref().map_or(own, |via| self.path(via));
            let line = match record {
                None => format!("{{\"path\":{},\"state\":\"free\"}}", json_string(path)),
                Some(lock) if self.live(lock) => {
                    held = true;
                    format!(
                        "{{\"path\":{},\"state\":\"held\",\"holder\":{}{},\"job\":{}{},\"expires\":{},\"remaining\":{}}}",
                        json_string(path),
                        json_string(lock.holder()),
                        note(lock),
                        json_string(lock.job()),
                        via.map_or_else(String::new, |via| format!(
                            ",\"via\":{}",
                            json_string(&via)
                        )),
                        lock.expires(),
                        remaining(lock.expires(), self.now)
                    )
                }
                Some(lock) => format!(
                    "{{\"path\":{},\"state\":\"expired\",\"holder\":{}{},\"job\":{},\"expires\":{},\"remaining\":0}}",
                    json_string(path),
                    json_string(lock.holder()),
                    note(lock),
                    json_string(lock.job()),
                    lock.expires()
                ),
            };
            lines.push((Stream::Stdout, line));
        }
        Decision {
            lines,
            exit: u8::from(held),
        }
    }

    /// `lock_line`: one record as `list` and `show` print it.
    fn lock_line(&self, lock: &LockRecord) -> String {
        let paths: Vec<String> = lock.paths().iter().map(|path| json_string(path)).collect();
        format!(
            "{{\"job\":{},\"holder\":{}{},\"state\":\"{}\",\"claimed\":{},\"expires\":{},\"remaining\":{}{},\"paths\":[{}],\"record\":{},\"acquisition\":{}}}",
            json_string(lock.job()),
            json_string(lock.holder()),
            note(lock),
            if self.live(lock) { "live" } else { "expired" },
            lock.claimed(),
            lock.expires(),
            remaining(lock.expires(), self.now),
            lock.parent().map_or_else(String::new, |parent| format!(
                ",\"parent\":{}",
                json_string(parent)
            )),
            paths.join(","),
            json_string(lock.raw().oid()),
            json_string(lock.acquisition().as_str())
        )
    }
}

/// `D_NOTE_JSON`: `,"note":<json>` for a record with a note, else nothing.
fn note(lock: &LockRecord) -> String {
    lock.note().map_or_else(String::new, |note| {
        format!(",\"note\":{}", json_string(note))
    })
}
