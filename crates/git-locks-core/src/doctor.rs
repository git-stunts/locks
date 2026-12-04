//! `doctor`'s structural diagnosis of one snapshot: each entry decoded on its
//! own, then every relationship evaluated by [`diagnose_relations`], the
//! predicates' diagnosis mode, and reported with the check, subject and
//! detail of the Bash `doctor` (`lib/175-doctor.sh`).
//!
//! Nothing here encodes a reservation invariant. Liveness, family
//! admissibility, semaphore room and prefix coverage are the predicates
//! module's; this module only decodes entries one at a time, which the
//! writers' decoder refuses as a whole, and translates each violation into
//! the reference's finding line.
//!
//! An entry whose record does not decode is reported once (`record-decodes`
//! for a job, `sem-record` for semaphore metadata or a slot) and enters the
//! diagnosed state as an opaque token, so no relationship check reads it.
//! Findings that would only restate that failure are suppressed, as the Bash
//! `doctor` suppresses them (PR #116): a child whose parent's job entry does
//! not decode is not `parent-missing`, a `paths/` entry that a job entry names
//! is not `path-ref-orphan`, and a semaphore whose metadata entry does not
//! decode is not `sem-meta`. The Bash `doctor` never decodes a `paths/` entry,
//! so one that does not decode is still the path entry a job's path names
//! (`path-ref-elsewhere`), or `path-ref-orphan` when no job entry names it.
//!
//! Findings come phase by phase in the reference's order (unknown entries,
//! records, the forward path index, the reverse path index, overlaps,
//! families, semaphores) and, within a phase, by subject, or for semaphores
//! by semaphore name. Within a phase the order may differ from the
//! reference's; the set of lines is the same.

use std::collections::{BTreeMap, BTreeSet};

use crate::decode::{Role, lock_record, meta_record, raw_record, role, slot_record};
use crate::{
    LockRecord, ReadError, Record, RecordProblem, Snapshot, State, StateEntry, Violation,
    diagnose_relations,
};

/// The checks `doctor` runs, in the order its summary lists them.
pub const DOCTOR_CHECKS: [&str; 16] = [
    "record-decodes",
    "job-ref-name",
    "path-ref-missing",
    "path-ref-elsewhere",
    "path-ref-orphan",
    "path-ref-stray",
    "path-overlap",
    "parent-missing",
    "parent-expired",
    "parent-holder",
    "family-cycle",
    "sem-meta",
    "sem-gen",
    "sem-record",
    "sem-capacity",
    "unknown-ref",
];

/// The store's own hook configuration, read without running any hook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookPolicy {
    /// `core.hooksPath` as `git config --path` reports it, or `None` when it
    /// is unset.
    pub configured: Option<Vec<u8>>,
    /// The absolute hook directory Git would use for the store.
    pub directory: Vec<u8>,
}

impl crate::Store {
    /// The store's hook configuration, as `doctor_hook_policy` reads it: with
    /// the store's isolation but without the hook override, which would hide
    /// the configured value.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError::Operational`] when Git cannot report either value.
    pub fn hook_policy(&self) -> Result<HookPolicy, ReadError> {
        let runner = crate::git::Runner::configuration(&self.git_dir, &self.environment);
        let said = |output: &std::process::Output| {
            let text = if output.status.success() || output.stderr.is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            let end = text
                .iter()
                .rposition(|byte| *byte != b'\n')
                .map_or(0, |at| at + 1);
            text.get(..end).unwrap_or_default().to_vec()
        };
        let failed = |what: &str, detail: &[u8]| {
            ReadError::Operational(format!(
                "cannot inspect {what}: {}",
                String::from_utf8_lossy(detail)
            ))
        };
        let configured = runner
            .run(&["config", "--path", "--get", "core.hooksPath"])
            .map_err(|error| failed("hook configuration", error.to_string().as_bytes()))?;
        let configured = match configured.status.code() {
            Some(0) => Some(said(&configured)),
            Some(1) => None,
            _ => return Err(failed("hook configuration", &said(&configured))),
        };
        let directory = runner
            .run(&["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
            .map_err(|error| failed("hook directory", error.to_string().as_bytes()))?;
        if !directory.status.success() {
            return Err(failed("hook directory", &said(&directory)));
        }
        Ok(HookPolicy {
            configured,
            directory: said(&directory),
        })
    }
}

/// One structural finding: a `finding` line's check, subject and detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The check that failed, one of [`DOCTOR_CHECKS`].
    pub check: &'static str,
    /// What it failed for: a job, a semaphore, `<semaphore>/<job>` or a ref.
    pub subject: String,
    /// The reference's explanation.
    pub detail: String,
}

impl Finding {
    fn new(check: &'static str, subject: impl Into<String>, detail: String) -> Self {
        Self {
            check,
            subject: subject.into(),
            detail,
        }
    }

    /// The reference's phase, which orders the lines.
    fn phase(&self) -> u8 {
        match self.check {
            "unknown-ref" => 0,
            "record-decodes" | "job-ref-name" => 1,
            "path-ref-missing" | "path-ref-elsewhere" => 2,
            "path-ref-orphan" | "path-ref-stray" => 3,
            "path-overlap" => 4,
            "parent-missing" | "parent-expired" | "parent-holder" | "family-cycle" => 5,
            _ => 6,
        }
    }

    /// The subject the reference groups by: a slot's semaphore for the
    /// semaphore phase, else the subject itself.
    fn group(&self) -> &str {
        if self.phase() == 6 {
            self.subject
                .split_once('/')
                .map_or(self.subject.as_str(), |(semaphore, _)| semaphore)
        } else {
            &self.subject
        }
    }
}

/// Every structural finding in `snapshot` at lease clock `now`. `hash_paths`
/// names the `paths/` entry of each path a decoded job record lists, in one
/// batch, as [`crate::Store::hash_paths`] does.
///
/// # Errors
///
/// Returns [`ReadError::Corrupt`] when an entry's blob is missing from the
/// snapshot, [`ReadError::UnsupportedFormat`] for a record that contains a NUL
/// byte, and `hash_paths`'s error when the paths cannot be hashed.
pub fn diagnose(
    snapshot: &Snapshot,
    now: u64,
    hash_paths: impl FnOnce(&[&str]) -> Result<Vec<String>, ReadError>,
) -> Result<Vec<Finding>, ReadError> {
    let mut findings = Vec::new();
    let mut entries = Vec::with_capacity(snapshot.entries.len());
    for raw in &snapshot.entries {
        let Some(bytes) = snapshot.blobs.get(&raw.oid) else {
            return Err(ReadError::Corrupt(format!(
                "object {} named by state entry {} is missing",
                raw.oid,
                String::from_utf8_lossy(&raw.name)
            )));
        };
        if bytes.contains(&0) {
            return Err(ReadError::UnsupportedFormat(format!(
                "record {} contains a NUL byte",
                raw.oid
            )));
        }
        let record = entry(&raw.name, &raw.oid, bytes, &mut findings);
        entries.push(StateEntry {
            name: raw.name.clone(),
            record,
        });
    }
    let state = State {
        root: snapshot.root.clone(),
        entries,
    };
    let view = View::new(snapshot, &state);
    let mut paths: Vec<&str> = Vec::new();
    let mut queued = BTreeSet::new();
    for lock in view.locks.values() {
        for path in lock.paths() {
            if queued.insert(path.as_str()) {
                paths.push(path);
            }
        }
    }
    let hashes = hash_paths(&paths)?;
    let known: BTreeMap<&str, String> = paths.into_iter().zip(hashes).collect();
    let violations = diagnose_relations(&state, now, |path| {
        known.get(path).cloned().unwrap_or_default()
    });
    for violation in violations {
        if let Some(finding) = view.finding(violation, &known) {
            findings.push(finding);
        }
    }
    findings.extend(view.undecoded_orphans());
    findings.sort_by(|a, b| (a.phase(), a.group()).cmp(&(b.phase(), b.group())));
    Ok(findings)
}

/// Decode one entry's record on its own, reporting a record that does not
/// decode or names another job or semaphore than its entry. The returned
/// record is what the relationship checks see: an opaque token for a record
/// they must not read.
fn entry(name: &[u8], oid: &str, bytes: &[u8], findings: &mut Vec<Finding>) -> Record {
    let opaque = || Record::Opaque(raw_record(oid, bytes));
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let reference = || format!("refs/locks/{}", text(name));
    match role(name) {
        Err(RecordProblem::UnknownSemaphoreEntry) => {
            findings.push(Finding::new(
                "unknown-ref",
                reference(),
                "a semaphore ref that is not meta, gen or a slot".to_owned(),
            ));
            opaque()
        }
        Err(_) => {
            findings.push(Finding::new(
                "unknown-ref",
                reference(),
                "a ref in the namespace that is not a job, path or semaphore ref".to_owned(),
            ));
            opaque()
        }
        Ok(Role::Opaque) => opaque(),
        Ok(Role::Lock { job: None }) => {
            lock_record(oid.to_owned(), bytes.to_vec()).map_or_else(|_| opaque(), Record::Lock)
        }
        Ok(Role::Lock { job: Some(job) }) => match lock_record(oid.to_owned(), bytes.to_vec()) {
            Ok(lock) => {
                if lock.job().as_bytes() != job {
                    findings.push(Finding::new(
                        "job-ref-name",
                        text(job),
                        format!("the job ref points at a record for job '{}'", lock.job()),
                    ));
                }
                Record::Lock(lock)
            }
            Err(problem) => {
                findings.push(Finding::new(
                    "record-decodes",
                    text(job),
                    format!("record {oid}: {problem}"),
                ));
                opaque()
            }
        },
        Ok(Role::Meta { semaphore }) => match meta_record(oid.to_owned(), bytes.to_vec()) {
            Ok(meta) => {
                // The reference still counts against a misnamed capacity.
                if meta.semaphore().as_bytes() != semaphore {
                    findings.push(Finding::new(
                        "sem-record",
                        text(semaphore),
                        format!("meta record names semaphore '{}'", meta.semaphore()),
                    ));
                }
                Record::SemaphoreMeta(meta)
            }
            Err(problem) => {
                findings.push(Finding::new(
                    "sem-record",
                    text(semaphore),
                    format!("meta record {oid}: {problem}"),
                ));
                opaque()
            }
        },
        Ok(Role::Slot { semaphore, job }) => {
            let subject = format!("{}/{}", text(semaphore), text(job));
            match slot_record(oid.to_owned(), bytes.to_vec()) {
                Ok(slot) => {
                    let mut named = true;
                    if slot.semaphore().as_bytes() != semaphore {
                        findings.push(Finding::new(
                            "sem-record",
                            subject.clone(),
                            format!("slot record {oid} names semaphore '{}'", slot.semaphore()),
                        ));
                        named = false;
                    }
                    if slot.job().as_bytes() != job {
                        findings.push(Finding::new(
                            "sem-record",
                            subject,
                            format!("slot record {oid} names job '{}'", slot.job()),
                        ));
                        named = false;
                    }
                    // The reference counts only a slot its entry names.
                    if named { Record::Slot(slot) } else { opaque() }
                }
                Err(problem) => {
                    findings.push(Finding::new(
                        "sem-record",
                        subject,
                        format!("slot record {oid}: {problem}"),
                    ));
                    opaque()
                }
            }
        }
    }
}

/// The raw and diagnosed entries a violation's finding line names.
struct View<'s> {
    /// Every entry's object ID, by entry name.
    oids: BTreeMap<String, &'s str>,
    /// Every `jobs/` entry's job, decoded or not, by the object ID it names,
    /// in byte order: the reference's `OID_JOBS`.
    jobs_by_oid: BTreeMap<&'s str, Vec<String>>,
    /// Decoded job records by the entry's job.
    locks: BTreeMap<String, &'s LockRecord>,
    /// `paths/` entries whose record does not decode.
    undecoded_paths: Vec<String>,
}

impl<'s> View<'s> {
    fn new(snapshot: &'s Snapshot, state: &'s State) -> Self {
        let mut oids = BTreeMap::new();
        let mut jobs_by_oid: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for raw in &snapshot.entries {
            let name = String::from_utf8_lossy(&raw.name).into_owned();
            if let Some(job) = name.strip_prefix("jobs/") {
                jobs_by_oid
                    .entry(raw.oid.as_str())
                    .or_default()
                    .push(job.to_owned());
            }
            oids.insert(name, raw.oid.as_str());
        }
        for jobs in jobs_by_oid.values_mut() {
            jobs.sort();
        }
        let mut locks = BTreeMap::new();
        let mut undecoded_paths = Vec::new();
        for entry in &state.entries {
            let name = String::from_utf8_lossy(&entry.name);
            match (&entry.record, name.strip_prefix("jobs/")) {
                (Record::Lock(lock), Some(job)) => {
                    locks.insert(job.to_owned(), lock);
                }
                (Record::Opaque(_), None) if name.starts_with("paths/") => {
                    undecoded_paths.push(name.into_owned());
                }
                _ => {}
            }
        }
        Self {
            oids,
            jobs_by_oid,
            locks,
            undecoded_paths,
        }
    }

    /// Whether any entry of `name` exists, decoded or not.
    fn has(&self, name: &str) -> bool {
        self.oids.contains_key(name)
    }

    /// The object ID an entry names, or an empty string for none.
    fn oid(&self, entry: &str) -> &str {
        self.oids.get(entry).copied().unwrap_or_default()
    }

    /// `${OID_JOBS[oid]}`: each job whose entry names `oid`, each followed by
    /// a space.
    fn jobs_of(&self, oid: &str) -> Option<String> {
        self.jobs_by_oid.get(oid).map(|jobs| {
            jobs.iter().fold(String::new(), |mut all, job| {
                all.push_str(job);
                all.push(' ');
                all
            })
        })
    }

    fn holder(&self, job: &str) -> &str {
        self.locks.get(job).map_or("", |lock| lock.holder())
    }

    fn elsewhere(&self, job: String, path: &str, found: &str) -> Finding {
        let jobs = self
            .jobs_of(found)
            .unwrap_or_else(|| "of no job ref".to_owned());
        Finding::new(
            "path-ref-elsewhere",
            job,
            format!("the path ref for '{path}' points at record {found} (job {jobs})"),
        )
    }

    fn orphan(entry: &str, oid: &str) -> Finding {
        Finding::new(
            "path-ref-orphan",
            format!("refs/locks/{entry}"),
            format!(
                "points at record {oid}, which no job ref points at: the path reads as held by nothing a release can name"
            ),
        )
    }

    /// The finding line for one violation, or `None` when it only restates a
    /// record that did not decode.
    fn finding(&self, violation: Violation, hashes: &BTreeMap<&str, String>) -> Option<Finding> {
        Some(match violation {
            Violation::PathIndexMissing { .. }
            | Violation::PathIndexElsewhere { .. }
            | Violation::PathIndexOrphan { .. }
            | Violation::PathIndexStray { .. } => return self.path_index(violation, hashes),
            Violation::ParentMissing { job, parent } => {
                if self.has(&format!("jobs/{parent}")) {
                    return None;
                }
                Finding::new(
                    "parent-missing",
                    job,
                    format!(
                        "names parent '{parent}', which has no job ref: a child cannot outlive its parent"
                    ),
                )
            }
            Violation::ParentExpired {
                job,
                parent,
                expires,
            } => Finding::new(
                "parent-expired",
                job,
                format!("parent '{parent}' expired at {expires}; sweep removes both"),
            ),
            Violation::ParentHolder { job, parent } => {
                let detail = format!(
                    "held by '{}' but parent '{parent}' is held by '{}'",
                    self.holder(&job),
                    self.holder(&parent)
                );
                Finding::new("parent-holder", job, detail)
            }
            Violation::FamilyCycle { job } => Finding::new(
                "family-cycle",
                job,
                "its parent chain returns to itself".to_owned(),
            ),
            Violation::PathOverlap {
                job,
                path,
                ancestor,
                owner,
            } => Finding::new(
                "path-overlap",
                job,
                format!("live path '{path}' overlaps '{ancestor}' owned by job {owner}"),
            ),
            Violation::SemaphoreMeta { semaphore } => {
                if self.has(&format!("sem/{semaphore}/meta")) {
                    return None;
                }
                Finding::new(
                    "sem-meta",
                    semaphore,
                    "no meta ref: the semaphore has no capacity".to_owned(),
                )
            }
            Violation::SemaphoreGeneration { semaphore } => Finding::new(
                "sem-gen",
                semaphore,
                "no gen ref: acquire and release cannot compare-and-swap".to_owned(),
            ),
            Violation::SemaphoreOverflow { semaphore } => Finding::new(
                "sem-capacity",
                semaphore,
                "live slot count overflows".to_owned(),
            ),
            Violation::SemaphoreCapacity {
                semaphore,
                live,
                capacity,
            } => Finding::new(
                "sem-capacity",
                semaphore,
                format!("{live} live slots over a capacity of {capacity}"),
            ),
        })
    }

    /// The finding line for one path index violation, as [`Self::finding`].
    fn path_index(&self, violation: Violation, hashes: &BTreeMap<&str, String>) -> Option<Finding> {
        Some(match violation {
            Violation::PathIndexMissing { job, path } => {
                // An entry that does not decode is still the path's entry.
                let entry = format!(
                    "paths/{}",
                    hashes.get(path.as_str()).map_or("", String::as_str)
                );
                if self.has(&entry) {
                    self.elsewhere(job, &path, self.oid(&entry))
                } else {
                    Finding::new(
                        "path-ref-missing",
                        job,
                        format!("no path ref for '{path}': a claim on it would not see this lock"),
                    )
                }
            }
            Violation::PathIndexElsewhere { job, path, found } => {
                self.elsewhere(job, &path, &found)
            }
            Violation::PathIndexOrphan { entry } => {
                let oid = self.oid(&entry);
                if self.jobs_by_oid.contains_key(oid) {
                    return None;
                }
                Self::orphan(&entry, oid)
            }
            Violation::PathIndexStray { entry } => {
                let oid = self.oid(&entry);
                let jobs = self.jobs_of(oid).unwrap_or_default();
                let jobs = jobs.strip_suffix(' ').unwrap_or(&jobs);
                Finding::new(
                    "path-ref-stray",
                    format!("refs/locks/{entry}"),
                    format!(
                        "points at record {oid} (job {jobs}) which lists no path hashing to this ref"
                    ),
                )
            }
            _ => return None,
        })
    }

    /// `path-ref-orphan` for each `paths/` entry that does not decode and
    /// that no job entry names; the relationship checks cannot see it.
    fn undecoded_orphans(&self) -> Vec<Finding> {
        self.undecoded_paths
            .iter()
            .filter_map(|entry| {
                let oid = self.oid(entry);
                (!self.jobs_by_oid.contains_key(oid)).then(|| Self::orphan(entry, oid))
            })
            .collect()
    }
}
