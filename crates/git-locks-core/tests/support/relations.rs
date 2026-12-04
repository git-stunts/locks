//! The relationship table: `tests/relations.rs` runs it through both modes of
//! the Rust evaluation, and `tests/read_state.rs` runs it through the Bash
//! reference's `validate_relations` (via `list`) and `doctor`, so each pairing
//! of a Bash message, a doctor code and a Rust violation is checked, not assumed.
//!
//! Every fixture is evaluated at 1000000, the `GIT_LOCKS_NOW` of the Bash
//! fixtures. In entry names and messages, `<h:PATH>` stands for the object ID
//! of the blob holding PATH's bytes in the store's hash format: the name of
//! that path's `paths/` entry.

/// A lock record for `$job`, held by `$holder` until `$expires`, with `$extra`
/// header lines and the newline-separated `$paths`.
macro_rules! lock {
    ($job:literal, $holder:literal, $expires:literal, $extra:literal, $paths:literal) => {
        concat!(
            "schema: git-locks/1\njob: ",
            $job,
            "\nholder: ",
            $holder,
            "\nclaimed: 1\nexpires: ",
            $expires,
            "\nacquisition: a-",
            $job,
            "\n",
            $extra,
            "paths:\n",
            $paths
        )
    };
}

/// Metadata for semaphore `s` with capacity `$capacity`.
macro_rules! meta {
    ($capacity:literal) => {
        concat!(
            "schema: git-locks-sem/1\nsemaphore: s\ncapacity: ",
            $capacity,
            "\ncreated: 1"
        )
    };
}

/// A `git-locks-slot/1` record of semaphore `s` for `$job` until `$expires`.
macro_rules! slot {
    ($job:literal, $expires:literal) => {
        concat!(
            "schema: git-locks-slot/1\nsemaphore: s\njob: ",
            $job,
            "\nholder: h\nclaimed: 1\nexpires: ",
            $expires,
            "\nacquisition: a-",
            $job
        )
    };
}

/// A semaphore generation token; never decoded.
const GEN: &str = "generation 1 1 1";

/// Metadata for a semaphore named `meta`, stored at the bare entry `sem/meta`.
const BARE_META: &str = "schema: git-locks-sem/1\nsemaphore: meta\ncapacity: 1\ncreated: 1";

/// Metadata for a semaphore named `gen`, stored at `sem/gen/meta`.
const BARE_GEN_META: &str = "schema: git-locks-sem/1\nsemaphore: gen\ncapacity: 1\ncreated: 1";

const P: &str = lock!("p", "h", "2000000", "", "p.md");
const C: &str = lock!("c", "h", "2000000", "parent: p\n", "c.md");
const J: &str = lock!("j", "h", "2000000", "", "j.md");
const K: &str = lock!("k", "h", "2000000", "", "k.md");
const GHOST: &str = lock!("ghost", "h", "2000000", "", "x.md");

/// One relationship fixture.
pub struct Relation {
    /// What the fixture shows.
    pub label: &'static str,
    /// `(entry, record)` rows of the state root.
    pub rows: &'static [(&'static str, &'static str)],
    /// The Bash reference's `store-read` detail from `validate_relations`, or
    /// `None` when it accepts the root.
    pub bash: Option<&'static str>,
    /// The codes of the Rust diagnosis, sorted; also the Bash `doctor`'s
    /// unless `doctor` says otherwise.
    pub codes: &'static [&'static str],
    /// The Bash `doctor` codes, sorted, where a known Bash reference bug makes
    /// them differ from `codes`: `doctor` reads a bare `sem/meta` or `sem/gen`
    /// as a semaphore's metadata or generation, and `validate_relations` does
    /// not (git-stunts/locks#213).
    pub doctor: Option<&'static [&'static str]>,
}

/// Each refusal of `validate_relations` at least once, the one finding only
/// diagnosis reports, a healthy store, and three independent violations.
pub const RELATIONS: &[Relation] = &[
    Relation {
        label: "healthy: a family, an expired lock under a live prefix, one job holding a prefix and a path under it, a filled semaphore",
        rows: &[
            ("jobs/p", P),
            ("paths/<h:p.md>", P),
            ("jobs/c", C),
            ("paths/<h:c.md>", C),
            ("jobs/old", lock!("old", "h", "1000000", "", "src/")),
            ("paths/<h:src/>", lock!("old", "h", "1000000", "", "src/")),
            ("jobs/new", lock!("new", "h", "2000000", "", "src/x.md")),
            (
                "paths/<h:src/x.md>",
                lock!("new", "h", "2000000", "", "src/x.md"),
            ),
            ("jobs/file", lock!("file", "h", "2000000", "", "a")),
            ("paths/<h:a>", lock!("file", "h", "2000000", "", "a")),
            ("jobs/dir", lock!("dir", "h", "2000000", "", "a/")),
            ("paths/<h:a/>", lock!("dir", "h", "2000000", "", "a/")),
            (
                "jobs/own",
                lock!("own", "h", "2000000", "", "lib/\nlib/x.md"),
            ),
            (
                "paths/<h:lib/>",
                lock!("own", "h", "2000000", "", "lib/\nlib/x.md"),
            ),
            (
                "paths/<h:lib/x.md>",
                lock!("own", "h", "2000000", "", "lib/\nlib/x.md"),
            ),
            ("sem/s/meta", meta!("2")),
            ("sem/s/gen", GEN),
            ("sem/s/slots/one", slot!("one", "2000000")),
            ("sem/s/slots/two", slot!("two", "1000001")),
            ("sem/s/slots/gone", slot!("gone", "1000000")),
        ],
        bash: None,
        codes: &[],
        doctor: None,
    },
    Relation {
        label: "missing parent",
        rows: &[("jobs/c", C), ("paths/<h:c.md>", C)],
        bash: Some("job c: missing parent p"),
        codes: &["parent-missing"],
        doctor: None,
    },
    Relation {
        label: "holder differs from the parent",
        rows: &[
            ("jobs/p", P),
            ("paths/<h:p.md>", P),
            (
                "jobs/c",
                lock!("c", "other", "2000000", "parent: p\n", "c.md"),
            ),
            (
                "paths/<h:c.md>",
                lock!("c", "other", "2000000", "parent: p\n", "c.md"),
            ),
        ],
        bash: Some("job c: holder differs from parent p"),
        codes: &["parent-holder"],
        doctor: None,
    },
    Relation {
        label: "parent cycle",
        rows: &[
            ("jobs/a", lock!("a", "h", "2000000", "parent: a\n", "a.md")),
            (
                "paths/<h:a.md>",
                lock!("a", "h", "2000000", "parent: a\n", "a.md"),
            ),
        ],
        bash: Some("job a: cycle through parent a"),
        codes: &["family-cycle"],
        doctor: None,
    },
    Relation {
        label: "missing path index",
        rows: &[("jobs/j", J)],
        bash: Some("job j: missing or inconsistent path index for 'j.md'"),
        codes: &["path-ref-missing"],
        doctor: None,
    },
    Relation {
        label: "missing path index for a path that JSON escapes",
        rows: &[("jobs/q", lock!("q", "h", "2000000", "", "a\"b\\c.md"))],
        bash: Some("job q: missing or inconsistent path index for 'a\"b\\c.md'"),
        codes: &["path-ref-missing"],
        doctor: None,
    },
    Relation {
        label: "inconsistent path index",
        rows: &[
            ("jobs/j", J),
            ("paths/<h:j.md>", K),
            ("jobs/k", K),
            ("paths/<h:k.md>", K),
        ],
        bash: Some("job j: missing or inconsistent path index for 'j.md'"),
        codes: &["path-ref-elsewhere", "path-ref-stray"],
        doctor: None,
    },
    Relation {
        label: "orphan path index",
        rows: &[
            ("jobs/j", J),
            ("paths/<h:j.md>", J),
            ("paths/<h:x.md>", GHOST),
        ],
        bash: Some("refs/locks/paths/<h:x.md>: orphan or stray path index"),
        codes: &["path-ref-orphan"],
        doctor: None,
    },
    Relation {
        label: "stray path index",
        rows: &[("jobs/j", J), ("paths/<h:j.md>", J), ("paths/<h:x.md>", J)],
        bash: Some("refs/locks/paths/<h:x.md>: orphan or stray path index"),
        codes: &["path-ref-stray"],
        doctor: None,
    },
    Relation {
        label: "live overlap between case-distinct jobs",
        rows: &[
            ("jobs/B", lock!("B", "h", "2000000", "", "src/")),
            ("paths/<h:src/>", lock!("B", "h", "2000000", "", "src/")),
            ("jobs/b", lock!("b", "h", "1000001", "", "src/x.md")),
            (
                "paths/<h:src/x.md>",
                lock!("b", "h", "1000001", "", "src/x.md"),
            ),
        ],
        bash: Some("job b: live path 'src/x.md' overlaps 'src/' owned by job B"),
        codes: &["path-overlap"],
        doctor: None,
    },
    Relation {
        label: "live overlap of a prefix under a prefix",
        rows: &[
            ("jobs/a", lock!("a", "h", "2000000", "", "src/")),
            ("paths/<h:src/>", lock!("a", "h", "2000000", "", "src/")),
            ("jobs/b", lock!("b", "h", "2000000", "", "src/x/")),
            ("paths/<h:src/x/>", lock!("b", "h", "2000000", "", "src/x/")),
        ],
        bash: Some("job b: live path 'src/x/' overlaps 'src/' owned by job a"),
        codes: &["path-overlap"],
        doctor: None,
    },
    Relation {
        label: "missing semaphore metadata",
        rows: &[("sem/s/gen", GEN)],
        bash: Some("semaphore s: missing capacity metadata"),
        codes: &["sem-meta"],
        doctor: None,
    },
    Relation {
        label: "missing semaphore generation",
        rows: &[("sem/s/meta", meta!("1"))],
        bash: Some("semaphore s: missing generation"),
        codes: &["sem-gen"],
        doctor: None,
    },
    Relation {
        label: "bare sem/meta beside sem/meta/gen: metadata only at sem/meta/meta",
        rows: &[("sem/meta", BARE_META), ("sem/meta/gen", GEN)],
        bash: Some("semaphore meta: missing capacity metadata"),
        codes: &["sem-meta"],
        doctor: Some(&[]),
    },
    Relation {
        label: "bare sem/gen beside sem/gen/meta: a generation only at sem/gen/gen",
        rows: &[("sem/gen", GEN), ("sem/gen/meta", BARE_GEN_META)],
        bash: Some("semaphore gen: missing generation"),
        codes: &["sem-gen"],
        doctor: Some(&[]),
    },
    Relation {
        label: "bare sem/meta alone names a semaphore with neither metadata nor generation",
        rows: &[("sem/meta", BARE_META)],
        bash: Some("semaphore meta: missing capacity metadata"),
        codes: &["sem-gen", "sem-meta"],
        doctor: Some(&["sem-gen"]),
    },
    Relation {
        label: "live slots over capacity",
        rows: &[
            ("sem/s/meta", meta!("1")),
            ("sem/s/gen", GEN),
            ("sem/s/slots/one", slot!("one", "2000000")),
            ("sem/s/slots/two", slot!("two", "1000001")),
        ],
        bash: Some("semaphore s: live slots exceed capacity"),
        codes: &["sem-capacity"],
        doctor: None,
    },
    Relation {
        label: "a weighted slot over capacity",
        rows: &[
            ("sem/s/meta", meta!("2")),
            ("sem/s/gen", GEN),
            (
                "sem/s/slots/w",
                "schema: git-locks-slot/2\nsemaphore: s\njob: w\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a-w\ncount: 3",
            ),
        ],
        bash: Some("semaphore s: live slots exceed capacity"),
        codes: &["sem-capacity"],
        doctor: None,
    },
    Relation {
        label: "a child of an expired parent: the one diagnosis-only finding",
        rows: &[
            ("jobs/p", lock!("p", "h", "1000000", "", "p.md")),
            ("paths/<h:p.md>", lock!("p", "h", "1000000", "", "p.md")),
            ("jobs/c", C),
            ("paths/<h:c.md>", C),
        ],
        bash: None,
        codes: &["parent-expired"],
        doctor: None,
    },
    Relation {
        label: "three independent violations",
        rows: &[
            ("jobs/c", C),
            ("paths/<h:c.md>", C),
            ("paths/<h:x.md>", GHOST),
            ("sem/s/meta", meta!("1")),
        ],
        bash: Some("job c: missing parent p"),
        codes: &["parent-missing", "path-ref-orphan", "sem-gen"],
        doctor: None,
    },
];

/// `text` with each `<h:PATH>` replaced by `hash(PATH)`.
pub fn expand(text: &str, hash: &impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("<h:") {
        let end = start + rest[start..].find('>').expect("a closed <h:...>");
        out.push_str(&rest[..start]);
        out.push_str(&hash(&rest[start + 3..end]));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
