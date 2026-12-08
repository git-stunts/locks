//! The renewal, release and sweep decision table: `tests/lifecycle.rs` runs
//! each case through the Rust planners and renders their decisions, and
//! `tests/read_state.rs` runs it through the Bash reference's `extend`,
//! `release` and `sweep`, so each pairing of a Bash line with a Rust decision
//! is checked, not assumed.
//!
//! | Bash line (at the PR's base) | Cases |
//! | --- | --- |
//! | `missing` from `cmd_extend` (`lib/140-extend.sh`) | "renew a missing job", "renew a missing job with a guard" |
//! | `renewal_refusal ... superseded` | "renew with a stale acquisition guard", "renew an expired lease with a stale guard", "renew with a glob-shaped guard" |
//! | `renewal_refusal ... expired` | "renew a lease whose expiry equals now", "renew an expired lease with a matching guard" |
//! | `extended` | "renew a live reservation", "renew with a matching acquisition guard", "renewal shortens a lease", "renew a child with a note" |
//! | `transaction_refusal` from `extend` and `release` | none: it reports a lost root comparison after the retries, which the replan loop of git-stunts/locks#147 owns |
//! | `released` from `cmd_release` (`lib/110-release.sh`) | every release case with a `released` line |
//! | `released` with `cascaded` | "release a parent and its descendants", "release a child and a parent in one command" |
//! | `nothing` with `superseded` | every release case labelled "stale" or "record as acquisition", and "several jobs in one release" |
//! | `nothing` without a reason | "release an absent job", "release an absent job with a guard", "several jobs in one release" |
//! | `swept` from `cmd_sweep` (`lib/150-sweep.sh`) | every sweep case with a `swept` line |
//! | `swept` with `cascaded` | "sweep an expired family", "sweep an expired child before its expired parent" |
//!
//! Every case is planned at 1000000, the `GIT_LOCKS_NOW` of the Bash
//! fixtures. Each stored lock is claimed at 1 with acquisition `a-<job>` (see
//! [`super::locks::Lock`]).

use super::locks::Lock;

/// The clock of every case.
pub const NOW: u64 = 1_000_000;
/// The expiry of a live stored lock.
const LIVE: u64 = 2_000_000;

/// The `--record` guard of a release.
#[derive(Clone, Copy, Debug)]
pub enum RecordGuard {
    /// No `--record`.
    Absent,
    /// The object ID of the job's stored record.
    Current,
    /// An object ID of the store's format that names no record.
    Stale,
}

/// The `--acquisition` guard of a renewal or release.
#[derive(Clone, Copy, Debug)]
pub enum AcquisitionGuard {
    /// No `--acquisition`.
    Absent,
    /// This identifier.
    Value(&'static str),
    /// The object ID of the job's stored record, passed as an acquisition.
    Record,
}

/// One `--job` of a release, with its guards in the order the command line
/// gives them.
pub struct Released {
    pub job: &'static str,
    pub record: RecordGuard,
    pub acquisition: AcquisitionGuard,
    /// Whether `--acquisition` comes before `--record`.
    pub reversed: bool,
}

/// One command of the case.
pub enum Command {
    /// `extend --job <job> --ttl <ttl>` with the guard given.
    Extend {
        job: &'static str,
        ttl: u64,
        acquisition: AcquisitionGuard,
    },
    /// `release` with one `--job` per entry.
    Release(&'static [Released]),
    /// `sweep`.
    Sweep,
}

/// One case: the stored locks, one command, its exit status, and the Bash
/// lines it prints. A refusal (exit 1) prints its line on stderr only.
pub struct LifecycleCase {
    pub label: &'static str,
    pub locks: &'static [Lock],
    pub command: Command,
    pub exit: i32,
    pub lines: &'static [&'static str],
}

const fn lock(job: &'static str, expires: u64, paths: &'static [&'static str]) -> Lock {
    Lock {
        job,
        holder: "h",
        expires,
        parent: None,
        note: None,
        paths,
    }
}

const fn child(
    job: &'static str,
    parent: &'static str,
    expires: u64,
    paths: &'static [&'static str],
) -> Lock {
    Lock {
        job,
        holder: "h",
        expires,
        parent: Some(parent),
        note: None,
        paths,
    }
}

const fn extend(job: &'static str, ttl: u64, acquisition: AcquisitionGuard) -> Command {
    Command::Extend {
        job,
        ttl,
        acquisition,
    }
}

const fn release(
    job: &'static str,
    record: RecordGuard,
    acquisition: AcquisitionGuard,
    reversed: bool,
) -> Released {
    Released {
        job,
        record,
        acquisition,
        reversed,
    }
}

const fn plain(job: &'static str) -> Released {
    release(job, RecordGuard::Absent, AcquisitionGuard::Absent, false)
}

const ONE: &[Lock] = &[lock("j", LIVE, &["x.md"])];
const STALE: AcquisitionGuard = AcquisitionGuard::Value("stale-owner");
const MATCHING: AcquisitionGuard = AcquisitionGuard::Value("a-j");

/// Each outcome of `cmd_extend`, `cmd_release` and `cmd_sweep`.
pub const CASES: &[LifecycleCase] = &[
    // ------------------------------------------------------------ extend
    LifecycleCase {
        label: "renew a live reservation",
        locks: &[lock("j", LIVE, &["x.md", "src/"])],
        command: extend("j", 1_000, AcquisitionGuard::Absent),
        exit: 0,
        lines: &[r#"{"event":"extended","job":"j","expires":1001000}"#],
    },
    LifecycleCase {
        label: "renew with a matching acquisition guard",
        locks: ONE,
        command: extend("j", 1_000, MATCHING),
        exit: 0,
        lines: &[r#"{"event":"extended","job":"j","expires":1001000}"#],
    },
    LifecycleCase {
        label: "renewal shortens a lease",
        locks: ONE,
        command: extend("j", 20, AcquisitionGuard::Absent),
        exit: 0,
        lines: &[r#"{"event":"extended","job":"j","expires":1000020}"#],
    },
    LifecycleCase {
        label: "renew a child with a note",
        locks: &[
            lock("p", LIVE, &["p.md"]),
            Lock {
                job: "c",
                holder: "h",
                expires: LIVE,
                parent: Some("p"),
                note: Some("n"),
                paths: &["c.md"],
            },
        ],
        command: extend("c", 30, AcquisitionGuard::Absent),
        exit: 0,
        lines: &[r#"{"event":"extended","job":"c","expires":1000030}"#],
    },
    LifecycleCase {
        label: "renew with a stale acquisition guard",
        locks: ONE,
        command: extend("j", 1_000, STALE),
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"superseded","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew with a glob-shaped guard",
        locks: ONE,
        command: extend("j", 1_000, AcquisitionGuard::Value("a-*")),
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"superseded","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew a lease whose expiry equals now",
        locks: &[lock("j", NOW, &["x.md"])],
        command: extend("j", 1_000, AcquisitionGuard::Absent),
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"expired","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew an expired lease with a matching guard",
        locks: &[lock("j", NOW - 1, &["x.md"])],
        command: extend("j", 1_000, MATCHING),
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"expired","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew an expired lease with a stale guard",
        locks: &[lock("j", NOW, &["x.md"])],
        command: extend("j", 1_000, STALE),
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"superseded","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew a missing job",
        locks: &[lock("other", LIVE, &["x.md"])],
        command: extend("j", 1_000, AcquisitionGuard::Absent),
        exit: 1,
        lines: &[r#"{"event":"missing","job":"j"}"#],
    },
    LifecycleCase {
        label: "renew a missing job with a guard",
        locks: &[lock("other", LIVE, &["x.md"])],
        command: extend("j", 1_000, STALE),
        exit: 1,
        lines: &[r#"{"event":"missing","job":"j"}"#],
    },
    // ------------------------------------------------------------ release
    LifecycleCase {
        label: "release with no guard",
        locks: &[lock("j", LIVE, &["x.md", "src/"])],
        command: Command::Release(&[plain("j")]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"j","paths":2}"#],
    },
    LifecycleCase {
        label: "release with a matching acquisition guard",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Absent, MATCHING, false)]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"j","paths":1}"#],
    },
    LifecycleCase {
        label: "release with a stale acquisition guard",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Absent, STALE, false)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with a stale glob-shaped acquisition guard",
        locks: ONE,
        command: Command::Release(&[release(
            "j",
            RecordGuard::Absent,
            AcquisitionGuard::Value("*"),
            false,
        )]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with a stale record guard",
        locks: ONE,
        command: Command::Release(&[release(
            "j",
            RecordGuard::Stale,
            AcquisitionGuard::Absent,
            false,
        )]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with both guards matching",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Current, MATCHING, false)]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"j","paths":1}"#],
    },
    LifecycleCase {
        label: "release with both guards matching, acquisition first",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Current, MATCHING, true)]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"j","paths":1}"#],
    },
    LifecycleCase {
        label: "release with a stale record and a matching acquisition",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Stale, MATCHING, false)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with a stale record and a matching acquisition, acquisition first",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Stale, MATCHING, true)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with a matching record and a stale acquisition",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Current, STALE, false)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with a matching record and a stale acquisition, acquisition first",
        locks: ONE,
        command: Command::Release(&[release("j", RecordGuard::Current, STALE, true)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release with the record ID as acquisition",
        locks: ONE,
        command: Command::Release(&[release(
            "j",
            RecordGuard::Absent,
            AcquisitionGuard::Record,
            false,
        )]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"j","reason":"superseded"}"#],
    },
    LifecycleCase {
        label: "release an absent job",
        locks: ONE,
        command: Command::Release(&[plain("missing")]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"missing"}"#],
    },
    LifecycleCase {
        label: "release an absent job with a guard",
        locks: ONE,
        command: Command::Release(&[release("missing", RecordGuard::Absent, STALE, false)]),
        exit: 0,
        lines: &[r#"{"event":"nothing","job":"missing"}"#],
    },
    LifecycleCase {
        label: "release an expired job",
        locks: &[lock("j", NOW, &["x.md"])],
        command: Command::Release(&[plain("j")]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"j","paths":1}"#],
    },
    LifecycleCase {
        label: "release a parent and its descendants",
        locks: &[
            lock("p", LIVE, &["p.md"]),
            child("d", "p", LIVE, &["d.md", "e.md"]),
            child("c", "p", NOW, &["c.md"]),
            child("g", "c", LIVE, &["g.md"]),
            lock("x", LIVE, &["x.md"]),
        ],
        command: Command::Release(&[plain("p")]),
        exit: 0,
        lines: &[r#"{"event":"released","job":"p","paths":5,"cascaded":["c","d","g"]}"#],
    },
    LifecycleCase {
        label: "release a child and a parent in one command",
        locks: &[lock("p", LIVE, &["p.md"]), child("c", "p", LIVE, &["c.md"])],
        command: Command::Release(&[plain("c"), plain("p")]),
        exit: 0,
        lines: &[
            r#"{"event":"released","job":"c","paths":1}"#,
            r#"{"event":"released","job":"p","paths":2,"cascaded":["c"]}"#,
        ],
    },
    LifecycleCase {
        label: "release a parent then its cascaded child in one command",
        locks: &[
            lock("p", LIVE, &["p.md"]),
            child("c", "p", LIVE, &["c.md", "d.md"]),
        ],
        command: Command::Release(&[plain("p"), plain("c")]),
        exit: 0,
        // Both lines count the child's paths from the same snapshot.
        lines: &[
            r#"{"event":"released","job":"p","paths":3,"cascaded":["c"]}"#,
            r#"{"event":"released","job":"c","paths":2}"#,
        ],
    },
    LifecycleCase {
        label: "several jobs in one release",
        locks: &[
            lock("a", LIVE, &["a.md"]),
            lock("b", LIVE, &["b.md"]),
            lock("c", LIVE, &["c.md"]),
        ],
        command: Command::Release(&[
            plain("missing"),
            release("a", RecordGuard::Absent, STALE, false),
            plain("b"),
            plain("b"),
            plain("c"),
        ]),
        exit: 0,
        lines: &[
            r#"{"event":"released","job":"b","paths":1}"#,
            r#"{"event":"released","job":"c","paths":1}"#,
            r#"{"event":"nothing","job":"a","reason":"superseded"}"#,
            r#"{"event":"nothing","job":"missing"}"#,
        ],
    },
    // ------------------------------------------------------------ sweep
    LifecycleCase {
        label: "sweep a store with no expired records",
        locks: &[lock("a", LIVE, &["a.md"]), lock("b", NOW + 1, &["b.md"])],
        command: Command::Sweep,
        exit: 0,
        lines: &[],
    },
    LifecycleCase {
        label: "sweep an empty store",
        locks: &[],
        command: Command::Sweep,
        exit: 0,
        lines: &[],
    },
    LifecycleCase {
        label: "sweep expired records and leave live ones",
        locks: &[
            lock("a", NOW, &["a.md"]),
            lock("b", LIVE, &["b.md"]),
            lock("c", NOW - 1, &["c.md", "src/"]),
        ],
        command: Command::Sweep,
        exit: 0,
        lines: &[
            r#"{"event":"swept","job":"a","holder":"h","expires":1000000}"#,
            r#"{"event":"swept","job":"c","holder":"h","expires":999999}"#,
        ],
    },
    LifecycleCase {
        label: "sweep an expired family",
        locks: &[
            lock("p", NOW, &["p.md"]),
            child("q", "p", LIVE, &["q.md"]),
            child("r", "q", LIVE, &["r.md"]),
            lock("x", LIVE, &["x.md"]),
        ],
        command: Command::Sweep,
        exit: 0,
        lines: &[
            r#"{"event":"swept","job":"p","holder":"h","expires":1000000,"cascaded":["q","r"]}"#,
        ],
    },
    LifecycleCase {
        label: "sweep an expired parent before its expired child with a live grandchild",
        locks: &[
            lock("a", NOW, &["a.md"]),
            child("b", "a", NOW, &["b.md"]),
            child("c", "b", LIVE, &["c.md"]),
            lock("x", LIVE, &["x.md"]),
        ],
        command: Command::Sweep,
        exit: 0,
        lines: &[
            r#"{"event":"swept","job":"a","holder":"h","expires":1000000,"cascaded":["b","c"]}"#,
        ],
    },
    LifecycleCase {
        label: "sweep an expired child before its expired parent",
        locks: &[
            lock("b", NOW, &["b.md"]),
            child("a", "b", NOW, &["a.md"]),
            child("c", "b", LIVE, &["c.md"]),
            child("d", "a", LIVE, &["d.md"]),
        ],
        command: Command::Sweep,
        exit: 0,
        lines: &[
            r#"{"event":"swept","job":"a","holder":"h","expires":1000000,"cascaded":["d"]}"#,
            r#"{"event":"swept","job":"b","holder":"h","expires":1000000,"cascaded":["c"]}"#,
        ],
    },
];
