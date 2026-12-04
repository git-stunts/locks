//! The claim refusal table: `tests/claim.rs` runs each case through the Rust
//! planner and renders its decisions, and `tests/read_state.rs` runs it
//! through the Bash reference's `claim` or `batch`, so each pairing of a Bash
//! refusal line with a Rust decision is checked, not assumed.
//!
//! Every case is planned at 1000000, the `GIT_LOCKS_NOW` of the Bash fixtures,
//! and every claim asks for a TTL of 1000 seconds.

/// The clock of every case.
pub const NOW: u64 = 1_000_000;
/// The TTL of every claim.
pub const TTL: u64 = 1_000;

/// A stored lock: `jobs/<job>` and a `paths/` entry per path name its record.
pub struct Lock {
    pub job: &'static str,
    pub holder: &'static str,
    pub expires: u64,
    pub parent: Option<&'static str>,
    pub note: Option<&'static str>,
    pub paths: &'static [&'static str],
}

impl Lock {
    /// The record, claimed at 1 with acquisition `a-<job>` and no `family`.
    pub fn text(&self) -> String {
        let parent = self
            .parent
            .map_or_else(String::new, |parent| format!("parent: {parent}\n"));
        let note = self
            .note
            .map_or_else(String::new, |note| format!("note: {note}\n"));
        format!(
            "schema: git-locks/1\njob: {}\nholder: {}\nclaimed: 1\nexpires: {}\n{parent}acquisition: a-{}\n{note}paths:\n{}\n",
            self.job,
            self.holder,
            self.expires,
            self.job,
            self.paths.join("\n")
        )
    }
}

/// The `(entry, record)` rows that store `locks`; `hash` names a path's
/// `paths/` entry.
pub fn rows(locks: &[Lock], hash: impl Fn(&str) -> String) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for lock in locks {
        let text = lock.text();
        rows.push((format!("jobs/{}", lock.job), text.clone()));
        for path in lock.paths {
            rows.push((format!("paths/{}", hash(path)), text.clone()));
        }
    }
    rows
}

/// One requested claim.
pub struct Claim {
    pub job: &'static str,
    pub holder: &'static str,
    pub parent: Option<&'static str>,
    pub paths: &'static [&'static str],
}

/// One case: the stored locks, the claims of one command (a `batch` when
/// there are several), and per claim the Bash refusal lines it prints, none
/// for an admissible claim.
pub struct ClaimCase {
    pub label: &'static str,
    pub locks: &'static [Lock],
    pub claims: &'static [Claim],
    pub refusals: &'static [&'static [&'static str]],
}

const fn live(job: &'static str, holder: &'static str, paths: &'static [&'static str]) -> Lock {
    Lock {
        job,
        holder,
        expires: 2_000_000,
        parent: None,
        note: None,
        paths,
    }
}

const fn claim(job: &'static str, paths: &'static [&'static str]) -> Claim {
    Claim {
        job,
        holder: "h",
        parent: None,
        paths,
    }
}

/// Each refusal `plan_claim` and `plan_family` emit.
pub const CASES: &[ClaimCase] = &[
    ClaimCase {
        label: "a path held directly, by a lock with a note",
        locks: &[Lock {
            note: Some("busy"),
            ..live("x", "other", &["a.md"])
        }],
        claims: &[claim("j", &["a.md"])],
        refusals: &[&[
            r#"{"event":"refused","path":"a.md","holder":"other","note":"busy","job":"x","expires":2000000}"#,
        ]],
    },
    ClaimCase {
        label: "a path equal to a held prefix",
        locks: &[live("x", "other", &["src/"])],
        claims: &[claim("j", &["src/"])],
        refusals: &[&[
            r#"{"event":"refused","path":"src/","holder":"other","job":"x","expires":2000000}"#,
        ]],
    },
    ClaimCase {
        label: "a path held via a prefix above it",
        locks: &[live("x", "other", &["src/"])],
        claims: &[claim("j", &["src/a.md"])],
        refusals: &[&[
            r#"{"event":"refused","path":"src/a.md","holder":"other","job":"x","via":"src/","expires":2000000}"#,
        ]],
    },
    ClaimCase {
        label: "a prefix held via a path under it",
        locks: &[live("x", "other", &["src/a.md"])],
        claims: &[claim("j", &["src/"])],
        refusals: &[&[
            r#"{"event":"refused","path":"src/","holder":"other","job":"x","via":"src/a.md","expires":2000000}"#,
        ]],
    },
    ClaimCase {
        label: "case-distinct jobs are different jobs",
        locks: &[live("A", "h", &["a.md"])],
        claims: &[claim("a", &["a.md"])],
        refusals: &[&[
            r#"{"event":"refused","path":"a.md","holder":"h","job":"A","expires":2000000}"#,
        ]],
    },
    ClaimCase {
        label: "a batch whose second claim duplicates the first",
        locks: &[],
        claims: &[claim("j1", &["a.md"]), claim("j2", &["a.md"])],
        refusals: &[
            &[],
            &[r#"{"event":"refused","reason":"duplicate","path":"a.md"}"#],
        ],
    },
    ClaimCase {
        label: "a duplicate via another record of the batch",
        locks: &[],
        claims: &[claim("j1", &["src/"]), claim("j2", &["src/a.md"])],
        refusals: &[
            &[],
            &[r#"{"event":"refused","reason":"duplicate","path":"src/a.md","via":"src/"}"#],
        ],
    },
    ClaimCase {
        label: "a cycle through the proposed ancestry",
        locks: &[
            live("a", "h", &["a.md"]),
            Lock {
                parent: Some("a"),
                ..live("b", "h", &["b.md"])
            },
        ],
        claims: &[Claim {
            parent: Some("b"),
            ..claim("a", &["a.md"])
        }],
        refusals: &[&[
            r#"{"event":"refused","reason":"parent","job":"a","parent":"b","detail":"cycle"}"#,
        ]],
    },
    ClaimCase {
        label: "replacement of a lock that has descendants",
        locks: &[
            live("p", "h", &["p.md"]),
            Lock {
                parent: Some("p"),
                ..live("c", "h", &["c.md"])
            },
        ],
        claims: &[claim("p", &["p.md"])],
        refusals: &[&[
            r#"{"event":"refused","reason":"parent","job":"p","parent":"p","detail":"descendants"}"#,
        ]],
    },
    ClaimCase {
        label: "a parent with another holder",
        locks: &[live("p", "other", &["p.md"])],
        claims: &[Claim {
            parent: Some("p"),
            ..claim("c", &["c.md"])
        }],
        refusals: &[&[
            r#"{"event":"refused","reason":"parent","job":"c","parent":"p","detail":"holder"}"#,
        ]],
    },
    ClaimCase {
        label: "a missing parent",
        locks: &[],
        claims: &[Claim {
            parent: Some("ghost"),
            ..claim("c", &["c.md"])
        }],
        refusals: &[&[
            r#"{"event":"refused","reason":"parent","job":"c","parent":"ghost","detail":"missing"}"#,
        ]],
    },
    ClaimCase {
        label: "a parent expiring exactly at now",
        locks: &[Lock {
            expires: NOW,
            ..live("p", "h", &["p.md"])
        }],
        claims: &[Claim {
            parent: Some("p"),
            ..claim("c", &["c.md"])
        }],
        refusals: &[&[
            r#"{"event":"refused","reason":"parent","job":"c","parent":"p","detail":"expired"}"#,
        ]],
    },
];
