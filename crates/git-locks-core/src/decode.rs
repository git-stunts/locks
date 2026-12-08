//! The record decoder: a raw [`Snapshot`] becomes typed records that keep their
//! stored bytes beside the values checked from them.
//!
//! Follows `parse_record` (`lib/050-the-snapshot.sh`), `validate_record` and
//! the per-entry checks of `validate_snapshot` (`lib/055-record-validation.sh`),
//! excluding its final `validate_relations` call. Where the Bash reference
//! writes a canonical number back over the stored text, this decoder keeps the
//! stored bytes in [`RawRecord`] and the canonical number in its own field.

use std::collections::BTreeMap;
use std::fmt;

use crate::{ReadError, Snapshot};

/// The lock record schema, `git-locks/1`.
pub const LOCK_SCHEMA: &str = "git-locks/1";
/// The semaphore metadata schema, `git-locks-sem/1`.
pub const SEMAPHORE_SCHEMA: &str = "git-locks-sem/1";
/// The schema of a slot record holding one slot, `git-locks-slot/1`.
pub const SLOT_SCHEMA: &str = "git-locks-slot/1";
/// The schema of a slot record holding a count of slots, `git-locks-slot/2`.
pub const WEIGHTED_SLOT_SCHEMA: &str = "git-locks-slot/2";
/// The largest count a `git-locks-slot/2` record may hold.
pub const SLOT_COUNT_MAX: u64 = 4_294_967_295;

/// The stored bytes of one record and the object ID that names them. The bytes
/// are the blob exactly as read; nothing normalizes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawRecord {
    oid: String,
    bytes: Vec<u8>,
}

impl RawRecord {
    /// The blob's object ID.
    #[must_use]
    pub fn oid(&self) -> &str {
        &self.oid
    }

    /// The blob's bytes, exactly as stored.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// An acquisition identifier: opaque, nonempty, one UTF-8 line. Two identifiers
/// are equal only when their bytes are equal; nothing normalizes case, spacing
/// or Unicode form (`docs/decisions/acquisition-identifiers.md`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Acquisition(String);

impl Acquisition {
    /// The identifier exactly as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A validated `git-locks/1` lock record, stored at `jobs/<job>` and at the
/// `paths/<hash>` entry of each of its paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockRecord {
    raw: RawRecord,
    job: String,
    holder: String,
    acquisition: Acquisition,
    claimed: u64,
    expires: u64,
    family: u64,
    parent: Option<String>,
    note: Option<String>,
    paths: Vec<String>,
}

impl LockRecord {
    /// The stored bytes and object ID.
    #[must_use]
    pub const fn raw(&self) -> &RawRecord {
        &self.raw
    }
    /// The job ID.
    #[must_use]
    pub fn job(&self) -> &str {
        &self.job
    }
    /// The holder, exactly as stored.
    #[must_use]
    pub fn holder(&self) -> &str {
        &self.holder
    }
    /// The acquisition identifier, exactly as stored.
    #[must_use]
    pub const fn acquisition(&self) -> &Acquisition {
        &self.acquisition
    }
    /// The canonical claim time.
    #[must_use]
    pub const fn claimed(&self) -> u64 {
        self.claimed
    }
    /// The canonical expiry time.
    #[must_use]
    pub const fn expires(&self) -> u64 {
        self.expires
    }
    /// The canonical family generation; 0 when the record has no `family` field.
    #[must_use]
    pub const fn family(&self) -> u64 {
        self.family
    }
    /// The parent job ID, or `None` when the field is absent or empty.
    #[must_use]
    pub fn parent(&self) -> Option<&str> {
        self.parent.as_deref()
    }
    /// The note, or `None` when the field is absent or empty.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }
    /// The stored paths in record order, exactly as stored.
    #[must_use]
    pub fn paths(&self) -> &[String] {
        &self.paths
    }
}

/// A validated `git-locks-sem/1` semaphore metadata record at `sem/<name>/meta`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemaphoreMeta {
    raw: RawRecord,
    semaphore: String,
    capacity: u64,
    created: u64,
}

impl SemaphoreMeta {
    /// The stored bytes and object ID.
    #[must_use]
    pub const fn raw(&self) -> &RawRecord {
        &self.raw
    }
    /// The semaphore name.
    #[must_use]
    pub fn semaphore(&self) -> &str {
        &self.semaphore
    }
    /// The canonical capacity, at least 1.
    #[must_use]
    pub const fn capacity(&self) -> u64 {
        self.capacity
    }
    /// The canonical creation time.
    #[must_use]
    pub const fn created(&self) -> u64 {
        self.created
    }
}

/// A validated `git-locks-slot/1` or `git-locks-slot/2` slot record at
/// `sem/<name>/slots/<job>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotRecord {
    raw: RawRecord,
    semaphore: String,
    job: String,
    holder: String,
    acquisition: Acquisition,
    claimed: u64,
    expires: u64,
    count: Option<u64>,
}

impl SlotRecord {
    /// The stored bytes and object ID.
    #[must_use]
    pub const fn raw(&self) -> &RawRecord {
        &self.raw
    }
    /// The semaphore name.
    #[must_use]
    pub fn semaphore(&self) -> &str {
        &self.semaphore
    }
    /// The job ID.
    #[must_use]
    pub fn job(&self) -> &str {
        &self.job
    }
    /// The holder, exactly as stored.
    #[must_use]
    pub fn holder(&self) -> &str {
        &self.holder
    }
    /// The acquisition identifier, exactly as stored.
    #[must_use]
    pub const fn acquisition(&self) -> &Acquisition {
        &self.acquisition
    }
    /// The canonical claim time.
    #[must_use]
    pub const fn claimed(&self) -> u64 {
        self.claimed
    }
    /// The canonical expiry time.
    #[must_use]
    pub const fn expires(&self) -> u64 {
        self.expires
    }
    /// The canonical `count` of a `git-locks-slot/2` record, or `None` for a
    /// `git-locks-slot/1` record.
    #[must_use]
    pub const fn count(&self) -> Option<u64> {
        self.count
    }
    /// The number of slots the record holds: its count, or 1.
    #[must_use]
    pub fn weight(&self) -> u64 {
        self.count.unwrap_or(1)
    }
}

/// The decoded record an entry names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// A `jobs/<job>` or `paths/<hash>` entry.
    Lock(LockRecord),
    /// A `sem/<name>/meta` entry.
    SemaphoreMeta(SemaphoreMeta),
    /// A `sem/<name>/slots/<job>` entry.
    Slot(SlotRecord),
    /// A `dirs/` entry or a semaphore `gen` entry: an opaque token, never decoded.
    Opaque(RawRecord),
}

impl Record {
    /// The stored bytes and object ID.
    #[must_use]
    pub const fn raw(&self) -> &RawRecord {
        match self {
            Self::Lock(record) => &record.raw,
            Self::SemaphoreMeta(record) => &record.raw,
            Self::Slot(record) => &record.raw,
            Self::Opaque(raw) => raw,
        }
    }
}

/// One entry of a decoded state root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateEntry {
    /// The entry path relative to the root, as the snapshot named it.
    pub name: Vec<u8>,
    /// The record the entry names.
    pub record: Record,
}

/// A decoded state root: every entry's record validated on its own. Relations
/// between records are checked by [`crate::validate_relations`] and
/// [`crate::diagnose_relations`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The root tree's object ID, or `None` for a store with no root.
    pub root: Option<String>,
    /// Every entry, in snapshot order.
    pub entries: Vec<StateEntry>,
}

/// Whether a refused record has a format this decoder does not support or is a
/// malformed instance of a format it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordClass {
    /// An unknown entry name or a schema other than the entry's role requires.
    UnsupportedFormat,
    /// A record of a supported format with a field or line outside its rule.
    Malformed,
}

/// Why one entry's record was refused. Each message equals the Bash reference's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordProblem {
    /// The record is not valid UTF-8.
    InvalidUtf8,
    /// A header key appears twice.
    DuplicateField(String),
    /// A header line before `paths:` is not `key: value`.
    InvalidHeaderLine,
    /// A slot record that is not `git-locks-slot/2` has a `count`.
    UnweightedCount,
    /// The `schema` field is not the one the entry's role requires.
    WrongSchema(&'static str),
    /// A numeric field is absent or not a decimal in `0..=i64::MAX`.
    InvalidNumber(&'static str),
    /// A semaphore's capacity is 0.
    ZeroCapacity,
    /// A `git-locks-slot/2` count is outside `2..=4294967295`.
    InvalidSlotCount,
    /// The `semaphore` field is outside the job-ID grammar.
    InvalidSemaphore,
    /// The `job` field is outside the job-ID grammar.
    InvalidJob,
    /// The `holder` field is empty, not one line, or contains a carriage return.
    InvalidHolder,
    /// The `acquisition` field is empty, not one line, or contains a carriage return.
    InvalidAcquisition,
    /// A nonempty `parent` field is outside the job-ID grammar.
    InvalidParent,
    /// The `note` field contains a carriage return.
    InvalidNote,
    /// A lock record has no paths.
    NoPaths,
    /// A lock record has an empty path line.
    EmptyPath,
    /// A stored path is absolute or has an empty, `.` or `..` component.
    InvalidPath,
    /// A record other than a lock record has lines after `paths:`.
    UnexpectedPaths,
    /// A `jobs/<job>` or slot entry's record names another job.
    DifferentJob,
    /// A semaphore entry's record names another semaphore.
    DifferentSemaphore,
    /// The entry name is outside `jobs/`, `paths/`, `dirs/` and `sem/`.
    UnknownEntry,
    /// A `sem/<name>/` entry is not `meta`, `gen` or `slots/<job>`.
    UnknownSemaphoreEntry,
}

impl RecordProblem {
    /// Whether the problem is an unsupported format or a malformed record.
    #[must_use]
    pub const fn class(&self) -> RecordClass {
        match self {
            Self::WrongSchema(_) | Self::UnknownEntry | Self::UnknownSemaphoreEntry => {
                RecordClass::UnsupportedFormat
            }
            _ => RecordClass::Malformed,
        }
    }

    /// Whether the problem concerns the entry rather than the record alone; the
    /// Bash message then omits the record's object ID.
    const fn about_entry(&self) -> bool {
        matches!(
            self,
            Self::DifferentJob
                | Self::DifferentSemaphore
                | Self::UnknownEntry
                | Self::UnknownSemaphoreEntry
        )
    }
}

impl fmt::Display for RecordProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8 => f.write_str("record is not valid UTF-8"),
            Self::DuplicateField(key) => write!(f, "duplicate field {key}"),
            Self::InvalidHeaderLine => f.write_str("invalid header line"),
            Self::UnweightedCount => f.write_str("an unweighted slot record declares a count"),
            Self::WrongSchema(schema) => write!(f, "expected schema {schema}"),
            Self::InvalidNumber(key) => write!(f, "invalid {key}"),
            Self::ZeroCapacity => f.write_str("capacity must be positive"),
            Self::InvalidSlotCount => f.write_str("invalid weighted slot count"),
            Self::InvalidSemaphore => f.write_str("invalid semaphore"),
            Self::InvalidJob => f.write_str("invalid job"),
            Self::InvalidHolder => f.write_str("invalid holder"),
            Self::InvalidAcquisition => f.write_str("invalid acquisition"),
            Self::InvalidParent => f.write_str("invalid parent"),
            Self::InvalidNote => f.write_str("invalid note"),
            Self::NoPaths => f.write_str("no paths"),
            Self::EmptyPath => f.write_str("empty stored path"),
            Self::InvalidPath => f.write_str("invalid stored path"),
            Self::UnexpectedPaths => f.write_str("unexpected paths"),
            Self::DifferentJob => f.write_str("record names a different job"),
            Self::DifferentSemaphore => f.write_str("record names a different semaphore"),
            Self::UnknownEntry => f.write_str("unknown state entry"),
            Self::UnknownSemaphoreEntry => f.write_str("unknown semaphore entry"),
        }
    }
}

/// One entry's record refused by the decoder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordError {
    /// The entry path relative to the root.
    pub entry: Vec<u8>,
    /// The object ID the entry names.
    pub oid: String,
    /// What is wrong.
    pub problem: RecordProblem,
}

impl fmt::Display for RecordError {
    /// The Bash reference's `store_error` detail: `refs/locks/<entry>: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entry = String::from_utf8_lossy(&self.entry);
        if self.problem.about_entry() {
            write!(f, "refs/locks/{entry}: {}", self.problem)
        } else {
            write!(
                f,
                "refs/locks/{entry}: record {}: {}",
                self.oid, self.problem
            )
        }
    }
}

/// The role an entry name gives its record, with the names the record must repeat.
pub(crate) enum Role<'a> {
    Lock { job: Option<&'a [u8]> },
    Meta { semaphore: &'a [u8] },
    Slot { semaphore: &'a [u8], job: &'a [u8] },
    Opaque,
}

/// The role of an entry, as the `case` statements of `validate_snapshot` assign it.
pub(crate) fn role(name: &[u8]) -> Result<Role<'_>, RecordProblem> {
    if let Some(job) = name.strip_prefix(b"jobs/") {
        return Ok(Role::Lock { job: Some(job) });
    }
    if name.starts_with(b"paths/") {
        return Ok(Role::Lock { job: None });
    }
    if name.starts_with(b"dirs/") {
        return Ok(Role::Opaque);
    }
    let Some(rest) = name.strip_prefix(b"sem/") else {
        return Err(RecordProblem::UnknownEntry);
    };
    // `${rest%%/*}` and `${rest#*/}`: without a slash both are the whole rest.
    let (semaphore, after) = rest
        .iter()
        .position(|byte| *byte == b'/')
        .map_or((rest, rest), |slash| (&rest[..slash], &rest[slash + 1..]));
    if after == b"meta" {
        Ok(Role::Meta { semaphore })
    } else if after == b"gen" {
        Ok(Role::Opaque)
    } else if let Some(job) = after.strip_prefix(b"slots/") {
        Ok(Role::Slot { semaphore, job })
    } else {
        Err(RecordProblem::UnknownSemaphoreEntry)
    }
}

/// `decimal_uint`: ASCII digits, leading zeros allowed, value in `0..=i64::MAX`.
pub(crate) fn decimal(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let digits = text.trim_start_matches('0');
    if digits.len() > 19 {
        return None;
    }
    let value: u64 = if digits.is_empty() {
        0
    } else {
        digits.parse().ok()?
    };
    (value <= i64::MAX.unsigned_abs()).then_some(value)
}

/// `valid_job`: `^[A-Za-z0-9][A-Za-z0-9._-]*$`.
pub(crate) fn valid_job(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// `valid_note`: one line without a carriage return. The record is already UTF-8.
fn valid_note(text: &str) -> bool {
    !text.contains(['\n', '\r'])
}

/// `valid_holder`: a nonempty `valid_note`.
fn valid_holder(text: &str) -> bool {
    !text.is_empty() && valid_note(text)
}

/// A stored path must already be a lexical key: the Bash `case "/${p}/"` patterns
/// `//*`, `*//*/*`, `*/./*` and `*/../*` refuse it. A single trailing slash, as in
/// a directory claim `src/`, is a valid key.
fn lexical_path(path: &str) -> bool {
    let wrapped = format!("/{path}/");
    let doubled = wrapped
        .find("//")
        .is_some_and(|at| at == 0 || wrapped[at + 2..].contains('/'));
    !(doubled || wrapped.contains("/./") || wrapped.contains("/../"))
}

/// The header fields and paths of one record, as `parse_record` reads them.
struct Parsed<'a> {
    fields: BTreeMap<&'a str, &'a str>,
    paths: String,
}

/// `parse_record`: header lines before `paths:`, first occurrence wins, and the
/// last structural error is the one reported.
fn parse(bytes: &[u8]) -> Result<Parsed<'_>, RecordProblem> {
    let mut text = std::str::from_utf8(bytes).map_err(|_| RecordProblem::InvalidUtf8)?;
    let mut fields = BTreeMap::new();
    let mut paths = String::new();
    let mut in_paths = false;
    let mut invalid = None;
    while !text.is_empty() {
        let (line, rest) = text.split_once('\n').unwrap_or((text, ""));
        text = rest;
        if in_paths {
            paths.push_str(line);
            paths.push('\n');
        } else if line == "paths:" {
            in_paths = true;
        } else if let Some((key, value)) = line.split_once(": ") {
            if fields.contains_key(key) {
                invalid = Some(RecordProblem::DuplicateField(key.to_owned()));
            } else {
                fields.insert(key, value);
            }
        } else {
            invalid = Some(RecordProblem::InvalidHeaderLine);
        }
    }
    if let Some(problem) = invalid {
        return Err(problem);
    }
    paths.pop();
    Ok(Parsed { fields, paths })
}

impl<'a> Parsed<'a> {
    fn field(&self, key: &str) -> &'a str {
        self.fields.get(key).copied().unwrap_or("")
    }

    fn number(&self, key: &'static str) -> Result<u64, RecordProblem> {
        decimal(self.field(key)).ok_or(RecordProblem::InvalidNumber(key))
    }

    fn schema(&self, expected: &'static str) -> Result<(), RecordProblem> {
        if self.field("schema") == expected {
            Ok(())
        } else {
            Err(RecordProblem::WrongSchema(expected))
        }
    }

    fn checked(
        &self,
        key: &str,
        rule: fn(&str) -> bool,
        problem: RecordProblem,
    ) -> Result<String, RecordProblem> {
        let value = self.field(key);
        if rule(value) {
            Ok(value.to_owned())
        } else {
            Err(problem)
        }
    }

    fn owner(&self) -> Result<(String, String, Acquisition), RecordProblem> {
        Ok((
            self.checked("job", valid_job, RecordProblem::InvalidJob)?,
            self.checked("holder", valid_holder, RecordProblem::InvalidHolder)?,
            Acquisition(self.checked(
                "acquisition",
                valid_holder,
                RecordProblem::InvalidAcquisition,
            )?),
        ))
    }

    fn no_paths(&self) -> Result<(), RecordProblem> {
        if self.paths.is_empty() {
            Ok(())
        } else {
            Err(RecordProblem::UnexpectedPaths)
        }
    }
}

/// `validate_record` for a lock record, in the Bash reference's check order.
fn lock(raw: RawRecord) -> Result<LockRecord, RecordProblem> {
    let parsed = parse(&raw.bytes)?;
    parsed.schema(LOCK_SCHEMA)?;
    let claimed = parsed.number("claimed")?;
    let expires = parsed.number("expires")?;
    // Older lock records may omit family; no membership changes means zero.
    let family = if parsed.fields.contains_key("family") {
        parsed.number("family")?
    } else {
        0
    };
    let (job, holder, acquisition) = parsed.owner()?;
    let parent = match parsed.field("parent") {
        "" => None,
        parent if valid_job(parent) => Some(parent.to_owned()),
        _ => return Err(RecordProblem::InvalidParent),
    };
    let note = parsed.checked("note", valid_note, RecordProblem::InvalidNote)?;
    if parsed.paths.is_empty() {
        return Err(RecordProblem::NoPaths);
    }
    let mut paths = Vec::new();
    for path in parsed.paths.split('\n') {
        if path.is_empty() {
            return Err(RecordProblem::EmptyPath);
        }
        if !lexical_path(path) {
            return Err(RecordProblem::InvalidPath);
        }
        paths.push(path.to_owned());
    }
    Ok(LockRecord {
        job,
        holder,
        acquisition,
        claimed,
        expires,
        family,
        parent,
        note: (!note.is_empty()).then_some(note),
        paths,
        raw,
    })
}

/// The stored bytes `bytes`, named by `oid`, kept undecoded.
pub(crate) fn raw_record(oid: &str, bytes: &[u8]) -> RawRecord {
    RawRecord {
        oid: oid.to_owned(),
        bytes: bytes.to_vec(),
    }
}

/// Decode `bytes`, named by `oid`, as a lock record: how a planner checks a
/// record it writes against the rules every reader applies.
pub(crate) fn lock_record(oid: String, bytes: Vec<u8>) -> Result<LockRecord, RecordProblem> {
    lock(RawRecord { oid, bytes })
}

/// `validate_record` for a semaphore metadata record.
fn meta(raw: RawRecord) -> Result<SemaphoreMeta, RecordProblem> {
    let parsed = parse(&raw.bytes)?;
    parsed.schema(SEMAPHORE_SCHEMA)?;
    let capacity = parsed.number("capacity")?;
    if capacity == 0 {
        return Err(RecordProblem::ZeroCapacity);
    }
    let created = parsed.number("created")?;
    let semaphore = parsed.checked("semaphore", valid_job, RecordProblem::InvalidSemaphore)?;
    parsed.no_paths()?;
    Ok(SemaphoreMeta {
        raw,
        semaphore,
        capacity,
        created,
    })
}

/// Decode `bytes`, named by `oid`, as semaphore metadata: how a planner checks
/// a record it writes against the rules every reader applies.
pub(crate) fn meta_record(oid: String, bytes: Vec<u8>) -> Result<SemaphoreMeta, RecordProblem> {
    meta(RawRecord { oid, bytes })
}

/// Decode `bytes`, named by `oid`, as a slot record of either schema.
pub(crate) fn slot_record(oid: String, bytes: Vec<u8>) -> Result<SlotRecord, RecordProblem> {
    slot(RawRecord { oid, bytes })
}

/// `validate_record` for a slot record of either schema.
fn slot(raw: RawRecord) -> Result<SlotRecord, RecordProblem> {
    let parsed = parse(&raw.bytes)?;
    let weighted = parsed.field("schema") == WEIGHTED_SLOT_SCHEMA;
    if !weighted && parsed.fields.contains_key("count") {
        return Err(RecordProblem::UnweightedCount);
    }
    parsed.schema(if weighted {
        WEIGHTED_SLOT_SCHEMA
    } else {
        SLOT_SCHEMA
    })?;
    let claimed = parsed.number("claimed")?;
    let expires = parsed.number("expires")?;
    let count = if weighted {
        let count = parsed.number("count")?;
        if !(2..=SLOT_COUNT_MAX).contains(&count) {
            return Err(RecordProblem::InvalidSlotCount);
        }
        Some(count)
    } else {
        None
    };
    let semaphore = parsed.checked("semaphore", valid_job, RecordProblem::InvalidSemaphore)?;
    let (job, holder, acquisition) = parsed.owner()?;
    parsed.no_paths()?;
    Ok(SlotRecord {
        raw,
        semaphore,
        job,
        holder,
        acquisition,
        claimed,
        expires,
        count,
    })
}

/// Decode and validate the record one entry names, then check the names the
/// entry and the record share.
fn entry(
    name: &[u8],
    raw: RawRecord,
    prior: Option<&Record>,
    note_parse: &impl Fn(&str),
) -> Result<Record, RecordProblem> {
    Ok(match role(name)? {
        Role::Opaque => Record::Opaque(raw),
        Role::Lock { job } => {
            let record = if let Some(Record::Lock(record)) = prior {
                record.clone()
            } else {
                note_parse(raw.oid());
                lock(raw)?
            };
            if job.is_some_and(|job| job != record.job.as_bytes()) {
                return Err(RecordProblem::DifferentJob);
            }
            Record::Lock(record)
        }
        Role::Meta { semaphore } => {
            note_parse(raw.oid());
            let record = meta(raw)?;
            if semaphore != record.semaphore.as_bytes() {
                return Err(RecordProblem::DifferentSemaphore);
            }
            Record::SemaphoreMeta(record)
        }
        Role::Slot { semaphore, job } => {
            note_parse(raw.oid());
            let record = slot(raw)?;
            if semaphore != record.semaphore.as_bytes() {
                return Err(RecordProblem::DifferentSemaphore);
            }
            if job != record.job.as_bytes() {
                return Err(RecordProblem::DifferentJob);
            }
            Record::Slot(record)
        }
    })
}

/// Decode every entry of a raw snapshot into a typed record that keeps its
/// stored bytes. Pure: no Git process runs.
///
/// # Errors
///
/// Returns [`ReadError::Record`] for the first entry, in snapshot order, whose
/// record or name the Bash reference's `validate_snapshot` refuses (excluding
/// relations between records), [`ReadError::UnsupportedFormat`] for a record
/// that contains a NUL byte, and [`ReadError::Corrupt`] when an entry's blob is
/// missing from the snapshot.
pub fn decode(snapshot: &Snapshot) -> Result<State, ReadError> {
    decode_observed(snapshot, |_| {})
}

pub(crate) fn decode_observed(
    snapshot: &Snapshot,
    note_parse: impl Fn(&str),
) -> Result<State, ReadError> {
    let mut entries: Vec<StateEntry> = Vec::with_capacity(snapshot.entries.len());
    // Job and path entries can name one lock blob. Reuse its decoded value,
    // but still validate each entry's role and independently check its name.
    let mut locks: BTreeMap<&str, usize> = BTreeMap::new();
    for raw_entry in &snapshot.entries {
        let Some(bytes) = snapshot.blobs.get(&raw_entry.oid) else {
            return Err(ReadError::Corrupt(format!(
                "object {} named by state entry {} is missing",
                raw_entry.oid,
                String::from_utf8_lossy(&raw_entry.name)
            )));
        };
        if bytes.contains(&0) {
            return Err(ReadError::UnsupportedFormat(format!(
                "record {} contains a NUL byte",
                raw_entry.oid
            )));
        }
        let raw = RawRecord {
            oid: raw_entry.oid.clone(),
            bytes: bytes.clone(),
        };
        let prior = locks
            .get(raw_entry.oid.as_str())
            .and_then(|index| entries.get(*index))
            .map(|entry| &entry.record);
        let record = entry(&raw_entry.name, raw, prior, &note_parse).map_err(|problem| {
            ReadError::Record(RecordError {
                entry: raw_entry.name.clone(),
                oid: raw_entry.oid.clone(),
                problem,
            })
        })?;
        if matches!(record, Record::Lock(_)) {
            locks.entry(raw_entry.oid.as_str()).or_insert(entries.len());
        }
        entries.push(StateEntry {
            name: raw_entry.name.clone(),
            record,
        });
    }
    Ok(State {
        root: snapshot.root.clone(),
        entries,
    })
}
