//! The semaphore decision table: `tests/semaphore.rs` runs each case through
//! the Rust semaphore planners and renders their decisions, and
//! `tests/read_state.rs` runs it through the Bash reference's `sem` and `with`
//! commands, so each pairing of a Bash line from `lib/170-semaphores.sh` with a
//! Rust decision is checked, not assumed.
//!
//! | Bash line (`lib/170-semaphores.sh` at the PR's base) | Cases |
//! | --- | --- |
//! | `sem_missing` (`missing`) from `plan_sem_acquire`, the release path, `show` and `delete` | every case labelled "missing" |
//! | `sem_refusal ... exists` | "create on an existing semaphore" |
//! | `sem_refusal ... capacity` from `plan_sem_acquire` | "a full semaphore of capacity one", "a weighted claim without room", "several semaphores, the last full" |
//! | `sem_refusal ... live` | "delete with a live slot" |
//! | `sem_refusal`'s `*)` arm, `transaction_refusal` | none: it reports a lost root comparison after the retries, which the replan loop of git-stunts/locks#149 owns |
//! | `created` | "create", "create at the integer limit" |
//! | `SEM_ACQUIRED_LINE` from `plan_sem_acquire` | every acquire case that admits |
//! | release path `nothing` | "release without a slot" |
//! | release path `nothing` with `superseded` | "release with a stale record guard", "release with a stale acquisition guard" |
//! | release path `released` | "release with both guards", "release an expired own slot" |
//! | `sem_show_line` | "show", "show a weighted slot" |
//! | `deleted` | "delete with only expired slots" |
//!
//! Every case is planned at 1000000, the `GIT_LOCKS_NOW` of the Bash
//! fixtures, and every acquisition asks for a TTL of 1000 seconds. An
//! expected line whose `record` or `acquisition` is `"*"` matches any value
//! there, because the Bash reference draws a random acquisition identifier.

/// The clock of every case.
pub const NOW: u64 = 1_000_000;
/// The TTL of every acquisition.
pub const TTL: u64 = 1_000;
/// The expiry of a live stored slot.
const LIVE: u64 = 2_000_000;

/// A stored slot of job `job`, claimed at 1 with acquisition `a-<job>`.
pub struct Slot {
    pub job: &'static str,
    pub expires: u64,
    /// `Some` for a `git-locks-slot/2` record.
    pub count: Option<u64>,
}

/// A stored semaphore: `sem/<name>/meta` with the capacity text as stored,
/// `sem/<name>/gen`, and a `sem/<name>/slots/<job>` entry per slot.
pub struct Sem {
    pub name: &'static str,
    pub capacity: &'static str,
    pub slots: &'static [Slot],
}

impl Slot {
    /// The record, as `plan_sem_acquire` writes one.
    pub fn text(&self, semaphore: &str) -> String {
        let (schema, count) = self.count.map_or_else(
            || ("git-locks-slot/1", String::new()),
            |count| ("git-locks-slot/2", format!("count: {count}\n")),
        );
        format!(
            "schema: {schema}\nsemaphore: {semaphore}\njob: {}\nholder: h\nclaimed: 1\nexpires: {}\nacquisition: a-{}\n{count}",
            self.job, self.expires, self.job
        )
    }
}

/// The `(entry, record)` rows that store `sems`, in Git's tree order.
pub fn rows(sems: &[Sem]) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for sem in sems {
        rows.push((
            format!("sem/{}/gen", sem.name),
            format!("generation {}\n", sem.name),
        ));
        rows.push((
            format!("sem/{}/meta", sem.name),
            format!(
                "schema: git-locks-sem/1\nsemaphore: {}\ncapacity: {}\ncreated: 1\n",
                sem.name, sem.capacity
            ),
        ));
        for slot in sem.slots {
            rows.push((
                format!("sem/{}/slots/{}", sem.name, slot.job),
                slot.text(sem.name),
            ));
        }
    }
    rows.sort();
    rows
}

/// The `--record` guard of a release.
#[derive(Clone, Copy)]
pub enum RecordGuard {
    /// No `--record`.
    Absent,
    /// The object ID of the job's stored slot.
    Current,
    /// An object ID of the store's format that names no record.
    Stale,
}

/// One command of the case.
pub enum Command {
    /// `sem create <name> --capacity <capacity>`.
    Create { name: &'static str, capacity: u64 },
    /// `sem acquire <name> --job <job> --holder h` for one semaphore without
    /// a count, otherwise `with --job <job> --holder h --sem <name[*count]>...
    /// -- true`, whose `acquired` lines alone are compared.
    Acquire {
        job: &'static str,
        sems: &'static [(&'static str, Option<u64>)],
    },
    /// `sem release <name> --job <job>` with the guards given.
    Release {
        name: &'static str,
        job: &'static str,
        record: RecordGuard,
        acquisition: Option<&'static str>,
    },
    /// `sem show <name>`.
    Show { name: &'static str },
    /// `sem delete <name>`.
    Delete { name: &'static str },
}

/// One case: the stored semaphores, one command, its exit status, and the
/// Bash lines it prints. A refusal (exit 1) prints its lines on stderr only.
pub struct SemCase {
    pub label: &'static str,
    pub sems: &'static [Sem],
    pub command: Command,
    pub exit: i32,
    pub lines: &'static [&'static str],
}

/// `line` with the value of `"record"` and `"acquisition"` replaced by `*`
/// wherever `expected` has `*` for that key.
pub fn masked(line: &str, expected: &str) -> String {
    let mut line = line.to_owned();
    for key in ["record", "acquisition"] {
        let star = format!("\"{key}\":\"*\"");
        if !expected.contains(&star) {
            continue;
        }
        let open = format!("\"{key}\":\"");
        let mut out = String::new();
        let mut rest = line.as_str();
        while let Some(at) = rest.find(&open) {
            out.push_str(&rest[..at]);
            out.push_str(&star);
            let value = &rest[at + open.len()..];
            rest = value.find('"').map_or("", |end| &value[end + 1..]);
        }
        out.push_str(rest);
        line = out;
    }
    line
}

const fn live(job: &'static str) -> Slot {
    Slot {
        job,
        expires: LIVE,
        count: None,
    }
}

const fn expired(job: &'static str) -> Slot {
    Slot {
        job,
        expires: NOW,
        count: None,
    }
}

const fn weighted(job: &'static str, count: u64) -> Slot {
    Slot {
        job,
        expires: LIVE,
        count: Some(count),
    }
}

const fn sem(name: &'static str, capacity: &'static str, slots: &'static [Slot]) -> Sem {
    Sem {
        name,
        capacity,
        slots,
    }
}

const fn release(
    job: &'static str,
    record: RecordGuard,
    acquisition: Option<&'static str>,
) -> Command {
    Command::Release {
        name: "s",
        job,
        record,
        acquisition,
    }
}

/// Each refusal and outcome of `sem_refusal`, `sem_missing`,
/// `plan_sem_acquire`, the release path, `show` and `delete`.
pub const CASES: &[SemCase] = &[
    SemCase {
        label: "create",
        sems: &[],
        command: Command::Create {
            name: "s",
            capacity: 3,
        },
        exit: 0,
        lines: &[r#"{"event":"created","semaphore":"s","capacity":3}"#],
    },
    SemCase {
        label: "create at the integer limit",
        sems: &[],
        command: Command::Create {
            name: "s",
            capacity: 9_223_372_036_854_775_807,
        },
        exit: 0,
        lines: &[r#"{"event":"created","semaphore":"s","capacity":9223372036854775807}"#],
    },
    SemCase {
        label: "create on an existing semaphore",
        sems: &[sem("s", "2", &[])],
        command: Command::Create {
            name: "s",
            capacity: 3,
        },
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"exists","semaphore":"s"}"#],
    },
    SemCase {
        label: "acquire on a missing semaphore",
        sems: &[sem("t", "1", &[])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 1,
        lines: &[r#"{"event":"missing","semaphore":"s"}"#],
    },
    SemCase {
        label: "acquire a free slot",
        sems: &[sem("s", "2", &[])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":1,"capacity":2,"record":"*","acquisition":"*"}"#,
        ],
    },
    SemCase {
        label: "a full semaphore of capacity one",
        sems: &[sem("s", "1", &[live("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 1,
        lines: &[
            r#"{"event":"refused","reason":"capacity","semaphore":"s","capacity":1,"live":1}"#,
        ],
    },
    SemCase {
        label: "an expired slot is evicted for a new one",
        sems: &[sem("s", "1", &[expired("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":1,"capacity":1,"record":"*","acquisition":"*"}"#,
        ],
    },
    SemCase {
        label: "a holder refresh keeps the acquisition",
        sems: &[sem("s", "1", &[live("j")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":1,"capacity":1,"record":"*","acquisition":"a-j"}"#,
        ],
    },
    SemCase {
        label: "a re-acquisition after expiry gets a new acquisition",
        sems: &[sem("s", "1", &[expired("j")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":1,"capacity":1,"record":"*","acquisition":"*"}"#,
        ],
    },
    SemCase {
        label: "a stored capacity with leading zeros",
        sems: &[sem("s", "0002", &[live("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":2,"capacity":2,"record":"*","acquisition":"*"}"#,
        ],
    },
    SemCase {
        label: "a weighted slot counts its weight",
        sems: &[sem("s", "3", &[weighted("w", 2)])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":3,"capacity":3,"record":"*","acquisition":"*"}"#,
        ],
    },
    SemCase {
        label: "a weighted refresh keeps its count and acquisition",
        sems: &[sem("s", "3", &[weighted("j", 2)])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", None)],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"s","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":2,"capacity":3,"record":"*","acquisition":"a-j","count":2}"#,
        ],
    },
    SemCase {
        label: "a weighted claim without room",
        sems: &[sem("s", "2", &[live("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("s", Some(2))],
        },
        exit: 1,
        lines: &[
            r#"{"event":"refused","reason":"capacity","semaphore":"s","capacity":2,"live":1}"#,
        ],
    },
    SemCase {
        label: "several semaphores, all admitted",
        sems: &[sem("a", "2", &[]), sem("b", "3", &[live("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("a", Some(1)), ("b", Some(2))],
        },
        exit: 0,
        lines: &[
            r#"{"event":"acquired","semaphore":"a","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":1,"capacity":2,"record":"*","acquisition":"*"}"#,
            r#"{"event":"acquired","semaphore":"b","job":"j","holder":"h","claimed":1000000,"expires":1001000,"live":3,"capacity":3,"record":"*","acquisition":"*","count":2}"#,
        ],
    },
    SemCase {
        label: "several semaphores, the last full",
        sems: &[sem("a", "2", &[]), sem("b", "1", &[live("x")])],
        command: Command::Acquire {
            job: "j",
            sems: &[("a", Some(1)), ("b", Some(1))],
        },
        exit: 1,
        lines: &[
            r#"{"event":"refused","reason":"capacity","semaphore":"b","capacity":1,"live":1}"#,
        ],
    },
    SemCase {
        label: "several semaphores, the last missing",
        sems: &[sem("a", "2", &[])],
        command: Command::Acquire {
            job: "j",
            sems: &[("a", Some(1)), ("z", Some(1))],
        },
        exit: 1,
        lines: &[r#"{"event":"missing","semaphore":"z"}"#],
    },
    SemCase {
        label: "release on a missing semaphore",
        sems: &[],
        command: release("j", RecordGuard::Absent, None),
        exit: 1,
        lines: &[r#"{"event":"missing","semaphore":"s"}"#],
    },
    SemCase {
        label: "release without a slot",
        sems: &[sem("s", "2", &[live("x")])],
        command: release("j", RecordGuard::Absent, None),
        exit: 0,
        lines: &[r#"{"event":"nothing","semaphore":"s","job":"j"}"#],
    },
    SemCase {
        label: "release with a stale record guard",
        sems: &[sem("s", "2", &[live("j")])],
        command: release("j", RecordGuard::Stale, Some("a-j")),
        exit: 0,
        lines: &[r#"{"event":"nothing","semaphore":"s","job":"j","reason":"superseded"}"#],
    },
    SemCase {
        label: "release with a stale acquisition guard",
        sems: &[sem("s", "2", &[live("j")])],
        command: release("j", RecordGuard::Current, Some("a-other")),
        exit: 0,
        lines: &[r#"{"event":"nothing","semaphore":"s","job":"j","reason":"superseded"}"#],
    },
    SemCase {
        label: "release with both guards",
        sems: &[sem("s", "2", &[live("j"), live("x")])],
        command: release("j", RecordGuard::Current, Some("a-j")),
        exit: 0,
        lines: &[r#"{"event":"released","semaphore":"s","job":"j","live":1,"capacity":2}"#],
    },
    SemCase {
        label: "release an expired own slot",
        sems: &[sem("s", "2", &[expired("j"), live("x")])],
        command: release("j", RecordGuard::Absent, None),
        exit: 0,
        lines: &[r#"{"event":"released","semaphore":"s","job":"j","live":1,"capacity":2}"#],
    },
    SemCase {
        label: "show",
        sems: &[sem("s", "02", &[live("x"), expired("y")])],
        command: Command::Show { name: "s" },
        exit: 0,
        lines: &[
            r#"{"semaphore":"s","capacity":2,"live":1,"slots":[{"job":"x","holder":"h","claimed":1,"expires":2000000,"remaining":1000000,"record":"*","acquisition":"a-x"}]}"#,
        ],
    },
    SemCase {
        label: "show a weighted slot",
        sems: &[sem("s", "3", &[weighted("w", 3)])],
        command: Command::Show { name: "s" },
        exit: 0,
        lines: &[
            r#"{"semaphore":"s","capacity":3,"live":3,"slots":[{"job":"w","holder":"h","claimed":1,"expires":2000000,"remaining":1000000,"record":"*","acquisition":"a-w","count":3}]}"#,
        ],
    },
    SemCase {
        label: "show on a missing semaphore",
        sems: &[],
        command: Command::Show { name: "s" },
        exit: 1,
        lines: &[r#"{"event":"missing","semaphore":"s"}"#],
    },
    SemCase {
        label: "delete with a live slot",
        sems: &[sem("s", "2", &[live("x"), expired("y")])],
        command: Command::Delete { name: "s" },
        exit: 1,
        lines: &[r#"{"event":"refused","reason":"live","semaphore":"s","live":1}"#],
    },
    SemCase {
        label: "delete with only expired slots",
        sems: &[sem("s", "2", &[expired("y")])],
        command: Command::Delete { name: "s" },
        exit: 0,
        lines: &[r#"{"event":"deleted","semaphore":"s"}"#],
    },
    SemCase {
        label: "delete on a missing semaphore",
        sems: &[],
        command: Command::Delete { name: "s" },
        exit: 1,
        lines: &[r#"{"event":"missing","semaphore":"s"}"#],
    },
];
