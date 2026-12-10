//! `claim` and `batch`: the claim planner's decisions published through the
//! crate's one retry loop, printed as `cmd_claim` and `cmd_batch`
//! (`lib/090-claim-planning.sh`, `lib/100-batch.sh`) print them.
//!
//! Each attempt reads the lease clock afresh, computes every claim's expiry
//! and draws a new acquisition ID, as `plan_claim` does after each snapshot.
//! A granted claim prints one `claimed` line on stdout, a batch one per record
//! in input order; a refusal prints every refusal line of every record on
//! stderr and exits 1, and nothing is written. The test gates
//! `GIT_LOCKS_PAUSE_AFTER_READ` and `GIT_LOCKS_PAUSE_BEFORE_COMMIT` pause as
//! `test_gate` does, and every root read appends a `snapshot` line to
//! `GIT_LOCKS_TRACE` ([`Traced`]).

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::fs::FileTypeExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use git_locks_core::{
    ClaimRequest, CommitError, Committed, Decision as Planned, Gate, GitCli, Grant, Pass,
    PlanError, Planner, Random, ReadError, Refusal, RetryPolicy, Snapshot, Source, SplitMix64,
    State, Store, SystemClock, WriteError, commit, plan_batch_deferred,
};

use crate::decision::{Decision, Reason, Stream};
use crate::environment::{self, Environment};
use crate::grammar::{INTEGER_MAX, past_range};
use crate::parse;
use crate::text::json_string;

/// Publish `claims` (one for `claim`, every record for `batch`) into `store`,
/// which store selection has validated.
pub(crate) fn run(claims: &[parse::Claim], environment: &Environment, store: PathBuf) -> Decision {
    let store = Store::with_environment(store, environment.variables().iter().cloned()).selected();
    let backend = GitCli::new(&store);
    let mut writer = Writer {
        claims,
        environment,
        random: SplitMix64::from_entropy(),
    };
    let seed = writer.random.next_u64();
    let outcome = commit(
        &Traced::new(&store, environment),
        &backend,
        &SystemClock,
        RetryPolicy::REPLAN,
        SplitMix64::new(seed),
        &mut writer,
    );
    match outcome {
        Ok(Committed::Published { value, .. }) => Decision {
            lines: value
                .decisions
                .iter()
                .filter_map(|decision| match decision {
                    Planned::Granted(grant) => Some((Stream::Stdout, claimed_line(grant))),
                    Planned::Refused(_) => None,
                })
                .collect(),
            exit: 0,
        },
        Ok(Committed::Refused(value)) => Decision {
            lines: value
                .decisions
                .iter()
                .flat_map(|decision| match decision {
                    Planned::Granted(_) => Vec::new(),
                    Planned::Refused(refusals) => refusals.iter().map(refusal_line).collect(),
                })
                .map(|line| (Stream::Stderr, line))
                .collect(),
            exit: 1,
        },
        Err(CommitError::Read(error)) => Decision::reference_store_read(&error),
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

/// The claim writer: requests from the parsed claims at each attempt's clock.
struct Writer<'c> {
    claims: &'c [parse::Claim],
    environment: &'c Environment,
    random: SplitMix64,
}

impl Writer<'_> {
    fn acquisition(&mut self, now: u64) -> String {
        new_acquisition(&mut self.random, now)
    }

    fn request(&mut self, claim: &parse::Claim, now: u64) -> Result<ClaimRequest, Decision> {
        if claim.ttl > INTEGER_MAX - now {
            return Err(Decision::error(
                Reason::Usage,
                &past_range("--ttl", "expiry", now),
            ));
        }
        Ok(ClaimRequest {
            job: claim.job.clone(),
            holder: claim.holder.clone(),
            expires: now + claim.ttl,
            parent: claim.parent.clone(),
            note: (!claim.note.is_empty()).then(|| claim.note.clone()),
            acquisition: self.acquisition(now),
            paths: claim.paths.clone(),
        })
    }
}

struct Outcome {
    decisions: Vec<Planned>,
    grants: BTreeMap<String, usize>,
}

impl Planner for Writer<'_> {
    type Value = Outcome;
    type Error = Decision;

    fn now(&mut self) -> Result<u64, Decision> {
        environment::clocks(self.environment).map(|clocks| clocks.lease)
    }

    fn plan(
        &mut self,
        state: &State,
        now: u64,
        hash: &dyn Fn(&[u8]) -> String,
    ) -> Result<Pass<Outcome>, Decision> {
        let requests = self
            .claims
            .iter()
            .map(|claim| self.request(claim, now))
            .collect::<Result<Vec<_>, _>>()?;
        let planned =
            plan_batch_deferred(state, &requests, now, hash).map_err(|error| match error {
                PlanError::FamilyExhausted(_) => {
                    Decision::error(Reason::StoreRead, &error.to_string())
                }
                PlanError::Conflict(_) | PlanError::Record { .. } => {
                    Decision::error(Reason::Failed, &error.to_string())
                }
            })?;
        let granted = planned.granted();
        let mut value = Outcome {
            decisions: planned.decisions,
            grants: BTreeMap::new(),
        };
        if !granted {
            return Ok(Pass::Refused(value));
        }
        // A bumped parent can also have a pending blob but no claim to report.
        for (index, decision) in value.decisions.iter().enumerate() {
            if let Planned::Granted(grant) = decision {
                value.grants.insert(grant.record.clone(), index);
            }
        }
        Ok(Pass::Publish {
            plan: planned.plan,
            blobs: planned.blobs,
            value,
        })
    }

    fn accept_blob_write(
        &self,
        planned: &str,
        written: &str,
        value: &mut Outcome,
    ) -> Result<(), WriteError> {
        if let Some(&index) = value.grants.get(planned)
            && let Planned::Granted(grant) = &mut value.decisions[index]
        {
            written.clone_into(&mut grant.record);
        }
        Ok(())
    }

    /// Every requested path, so their `paths/` and `dirs/` entries are named
    /// from the one batch that also hashes the stored paths.
    fn paths(&self) -> Vec<String> {
        self.claims
            .iter()
            .flat_map(|claim| claim.paths.iter().cloned())
            .collect()
    }

    fn gate(&mut self, gate: Gate) {
        let name = match gate {
            Gate::AfterRead => "GIT_LOCKS_PAUSE_AFTER_READ",
            Gate::BeforeCommit => "GIT_LOCKS_PAUSE_BEFORE_COMMIT",
        };
        test_gate(self.environment, name);
    }
}

/// `test_gate`: with the test hooks on and the gate set to a file, announce
/// the pause in `<file>.ready` and wait until the file exists. A FIFO the test
/// made gets one `ready` line and the wait has no cap; otherwise the marker
/// is created and the wait ends after 600 checks. Each pause uses the same
/// `sleep 0.05` command as Bash so a fixture can supply its own pause.
pub(crate) fn test_gate(environment: &Environment, name: &str) {
    test_gate_until(environment, name, &|| false);
}

/// [`test_gate`] that also stops waiting once `stop` holds, as a Bash trap
/// ends the gate's sleep loop: `gc` stops at a pending INT or TERM.
pub(crate) fn test_gate_until(environment: &Environment, name: &str, stop: &dyn Fn() -> bool) {
    if environment
        .get("GIT_LOCKS_TEST_HOOKS")
        .is_none_or(|value| value != "1")
    {
        return;
    }
    let Some(file) = environment.get(name).filter(|file| !file.is_empty()) else {
        return;
    };
    let file = PathBuf::from(file);
    let mut ready = file.clone().into_os_string();
    ready.push(".ready");
    let ready = PathBuf::from(ready);
    let fifo = std::fs::metadata(&ready).is_ok_and(|metadata| metadata.file_type().is_fifo());
    if fifo {
        if let Ok(mut pipe) = OpenOptions::new().write(true).open(&ready) {
            let _ = pipe.write_all(b"ready\n");
        }
    } else {
        let _ = std::fs::File::create(&ready);
    }
    let mut pause = Command::new("sleep");
    pause
        .arg("0.05")
        .env_clear()
        .envs(environment.variables().iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut checks = 0_u32;
    while !file.exists() && (fifo || checks < 600) && !stop() {
        if pause.status().is_err() {
            std::thread::sleep(Duration::from_millis(50));
        }
        checks = checks.saturating_add(1);
    }
}

/// A store whose validated root reads append `snapshot <entries>` to
/// `GIT_LOCKS_TRACE` under the test hooks. Diagnostic reads trace the captured
/// snapshot before diagnosing it, as the Bash reference does.
pub(crate) struct Traced<'s> {
    store: &'s Store,
    trace: Option<PathBuf>,
    record_capture_directory: Option<PathBuf>,
}

impl<'s> Traced<'s> {
    pub(crate) fn new(store: &'s Store, environment: &Environment) -> Self {
        let hooks = environment
            .get("GIT_LOCKS_TEST_HOOKS")
            .is_some_and(|value| value == "1");
        let trace = environment
            .get("GIT_LOCKS_TRACE")
            .filter(|file| hooks && !file.is_empty())
            .map(PathBuf::from);
        Self {
            store,
            trace,
            record_capture_directory: None,
        }
    }

    /// Keep the semaphore snapshot's temporary-directory check on the read
    /// that supplies the records to the planner.
    pub(crate) fn for_semaphore(store: &'s Store, environment: &Environment) -> Self {
        let mut source = Self::new(store, environment);
        source.record_capture_directory = environment
            .get("TMPDIR")
            .filter(|directory| !directory.is_empty())
            .map(PathBuf::from);
        source
    }
}

impl Traced<'_> {
    /// Append `snapshot <entries>` to the trace, when there is one.
    fn note(&self, snapshot: &Snapshot) {
        self.trace_line(format_args!("snapshot {}", snapshot.entries.len()));
    }

    fn trace_line(&self, line: std::fmt::Arguments<'_>) {
        if let Some(trace) = &self.trace
            && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(trace)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Capture and trace the snapshot that `doctor` will diagnose.
    pub(crate) fn read_diagnostic_state(&self) -> Result<Snapshot, ReadError> {
        let snapshot = self.read_state()?;
        self.note(&snapshot);
        Ok(snapshot)
    }

    /// The offline recovery reader, with the same traced snapshot event.
    pub(crate) fn read_recovery_state(&self) -> Result<Snapshot, ReadError> {
        let snapshot = self.store.read_recovery_state()?;
        self.note(&snapshot);
        Ok(snapshot)
    }

    /// [`Store::read_legacy_state`], traced as every read is.
    pub(crate) fn read_legacy_state(&self) -> Result<Snapshot, ReadError> {
        let snapshot = self.store.read_legacy_state()?;
        self.note(&snapshot);
        Ok(snapshot)
    }
}

impl Source for Traced<'_> {
    fn read_state(&self) -> Result<Snapshot, ReadError> {
        let snapshot = self.store.read_state()?;
        if !snapshot.entries.is_empty()
            && let Some(directory) = &self.record_capture_directory
            && let Err(error) = std::fs::metadata(directory)
            && error.kind() == std::io::ErrorKind::NotFound
        {
            return Err(ReadError::Operational(format!(
                "cannot prepare record capture in TMPDIR: {error}"
            )));
        }
        Ok(snapshot)
    }

    fn note_record_parse(&self, oid: &str) {
        self.trace_line(format_args!("parse {oid}"));
    }

    fn note_validated_snapshot(&self, snapshot: &Snapshot) {
        self.note(snapshot);
    }

    fn hash(&self, bytes: &[u8]) -> Result<String, ReadError> {
        self.store.hash(bytes)
    }

    fn hash_paths(&self, paths: &[&str]) -> Result<Vec<String>, ReadError> {
        self.store.hash_paths(paths)
    }
}

/// `new_acquisition`: the clock, the process ID and two 15-bit draws.
pub(crate) fn new_acquisition(random: &mut SplitMix64, now: u64) -> String {
    let first = random.next_u64() % 32_768;
    let second = random.next_u64() % 32_768;
    format!("{now}-{:05}-{first:05}{second:05}", std::process::id())
}

/// `"key":<json>` when `value` is present, with a leading comma.
fn optional(key: &str, value: Option<&str>) -> String {
    value.map_or_else(String::new, |value| {
        format!(",\"{key}\":{}", json_string(value))
    })
}

/// The `claimed` line `plan_claim` builds.
pub(crate) fn claimed_line(grant: &Grant) -> String {
    let paths: Vec<String> = grant.paths.iter().map(|path| json_string(path)).collect();
    format!(
        "{{\"event\":\"claimed\",\"job\":{},\"holder\":{}{},\"claimed\":{},\"expires\":{}{},\"paths\":[{}],\"record\":{},\"acquisition\":{}}}",
        json_string(&grant.job),
        json_string(&grant.holder),
        optional("note", grant.note.as_deref()),
        grant.claimed,
        grant.expires,
        optional("parent", grant.parent.as_deref()),
        paths.join(","),
        json_string(&grant.record),
        json_string(&grant.acquisition),
    )
}

/// One refusal line, as `refusal`, `parent_refusal` and `duplicate_refusal`
/// (`lib/070-refusals.sh`) print it.
pub(crate) fn refusal_line(refusal: &Refusal) -> String {
    match refusal {
        Refusal::Held {
            path,
            holder,
            note,
            job,
            via,
            expires,
        } => format!(
            "{{\"event\":\"refused\",\"path\":{},\"holder\":{}{},\"job\":{}{},\"expires\":{expires}}}",
            json_string(path),
            json_string(holder),
            optional("note", note.as_deref()),
            json_string(job),
            optional("via", via.as_deref()),
        ),
        Refusal::Duplicate { path, via } => format!(
            "{{\"event\":\"refused\",\"reason\":\"duplicate\",\"path\":{}{}}}",
            json_string(path),
            optional("via", via.as_deref()),
        ),
        Refusal::Parent {
            job,
            parent,
            detail,
        } => format!(
            "{{\"event\":\"refused\",\"reason\":\"parent\",\"job\":{},\"parent\":{},\"detail\":\"{}\"}}",
            json_string(job),
            json_string(parent),
            detail.as_str()
        ),
    }
}
