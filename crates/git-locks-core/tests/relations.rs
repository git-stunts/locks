//! The predicates and the two relationship modes on states built in memory, in
//! both hash formats. `tests/read_state.rs` pairs the same table with the Bash
//! reference; the source checks at the end keep the predicates single-sourced.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use git_locks_core::{
    FamilyFault, LockRecord, ReadError, Record, State, Violation, ancestors, covers, decode,
    diagnose_relations, family_admissible, has_children, has_room, is_live, live_slot_count,
    on_parent_cycle, remaining, validate_relations, within_capacity,
};

mod support {
    pub mod objects;
    pub mod random;
    pub mod relations;
}
use support::objects::{FORMATS, blob_oid, snapshot};
use support::random::Bytes;
use support::relations::{RELATIONS, expand};

/// The clock of every fixture: the Bash fixtures' `GIT_LOCKS_NOW`.
const NOW: u64 = 1_000_000;

/// A decoded state of `(entry, record)` rows whose `<h:PATH>` names are expanded.
fn state(format: &str, rows: &[(String, Vec<u8>)]) -> State {
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    decode(&snapshot(format, &rows)).unwrap_or_else(|error| panic!("{format}: {error}"))
}

fn rows_of(format: &str, rows: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    let hash = |path: &str| blob_oid(format, path.as_bytes());
    rows.iter()
        .map(|(name, record)| (expand(name, &hash), record.as_bytes().to_vec()))
        .collect()
}

fn codes(violations: &[Violation]) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = violations.iter().map(Violation::code).collect();
    codes.sort_unstable();
    codes
}

/// The two modes on one state, with the shared-evaluation invariant checked:
/// the mutation verdict is the first diagnosis finding that is not
/// diagnosis-only, and nothing else.
fn both_modes(format: &str, state: &State) -> (Result<(), ReadError>, Vec<Violation>) {
    let hash = |path: &str| blob_oid(format, path.as_bytes());
    let mutation = validate_relations(state, NOW, hash);
    let diagnosis = diagnose_relations(state, NOW, hash);
    let first = diagnosis
        .iter()
        .find(|violation| !violation.diagnosis_only())
        .cloned();
    match (&mutation, first) {
        (Ok(()), None) => {}
        (Err(ReadError::Relation(refused)), Some(first)) => assert_eq!(*refused, first),
        (mutation, first) => panic!(
            "{format}: the modes disagree: mutation {mutation:?}, diagnosis {diagnosis:?} (first {first:?})"
        ),
    }
    (mutation, diagnosis)
}

// ---------------------------------------------------------------- predicates

#[test]
fn liveness_is_one_comparison_where_equality_is_expired() {
    assert!(!is_live(NOW - 1, NOW), "expires = now - 1 is expired");
    assert!(!is_live(NOW, NOW), "expires = now is expired");
    assert!(is_live(NOW + 1, NOW), "expires = now + 1 is live");
    assert!(!is_live(0, 0));
    assert!(is_live(u64::MAX, u64::MAX - 1));
}

#[test]
fn remaining_time_is_zero_once_expired_and_never_wraps() {
    assert_eq!(remaining(NOW + 14_400, NOW), 14_400);
    assert_eq!(remaining(NOW + 1, NOW), 1, "the last live second");
    assert_eq!(remaining(NOW, NOW), 0, "expires = now is expired");
    assert_eq!(remaining(NOW - 1, NOW), 0, "an expired slot has none left");
    assert_eq!(remaining(0, u64::MAX), 0);
    assert_eq!(remaining(u64::MAX, 0), u64::MAX);
}

#[test]
fn ancestors_are_the_directory_keys_above_a_path_shortest_first() {
    let all = |path| ancestors(path).collect::<Vec<_>>();
    assert_eq!(all("a/b/c.md"), ["a/", "a/b/"]);
    assert_eq!(all("a/b/"), ["a/"], "a prefix of a prefix");
    assert!(all("a/").is_empty());
    assert!(all("c.md").is_empty());
    assert!(all("").is_empty());
}

#[test]
fn a_key_covers_itself_and_what_lies_under_a_directory_key() {
    assert!(covers("src/", "src/"), "a prefix equal to a path");
    assert!(covers("src/", "src/x/"), "a prefix of a prefix");
    assert!(covers("src/", "src/x/y.md"));
    assert!(covers("a.md", "a.md"));
    assert!(!covers("src", "src/x.md"), "a file key covers only itself");
    assert!(!covers("src/x/", "src/"));
    assert!(!covers("src/", "srcs/x.md"));
    assert!(!covers("Src/", "src/x.md"), "keys compare byte for byte");
}

fn lock_text(job: &str, holder: &str, expires: u64, parent: Option<&str>) -> String {
    let parent = parent.map_or_else(String::new, |parent| format!("parent: {parent}\n"));
    format!(
        "schema: git-locks/1\njob: {job}\nholder: {holder}\nclaimed: 1\nexpires: {expires}\nacquisition: a\n{parent}paths:\n{job}.md"
    )
}

fn lock(job: &str, holder: &str, expires: u64, parent: Option<&str>) -> LockRecord {
    let text = lock_text(job, holder, expires, parent);
    let decoded = decode(&snapshot(
        "sha1",
        &[(&format!("jobs/{job}"), text.as_bytes())],
    ))
    .expect("a valid lock");
    match &decoded.entries[0].record {
        Record::Lock(lock) => lock.clone(),
        other => panic!("not a lock: {other:?}"),
    }
}

#[test]
fn family_modes_preserve_their_verdicts_on_the_same_parent() {
    let missing = Violation::ParentMissing {
        job: "c".into(),
        parent: "p".into(),
    };
    let expired = Violation::ParentExpired {
        job: "c".into(),
        parent: "p".into(),
        expires: NOW,
    };
    let holder = Violation::ParentHolder {
        job: "c".into(),
        parent: "p".into(),
    };
    let cases = [
        (
            None,
            Err(FamilyFault::Missing),
            Some(missing.clone()),
            vec![missing],
        ),
        (Some(("h", NOW + 1)), Ok(()), None, vec![]),
        (
            Some(("h", NOW)),
            Err(FamilyFault::Expired),
            None,
            vec![expired.clone()],
        ),
        (
            Some(("H", NOW + 1)),
            Err(FamilyFault::Holder),
            Some(holder.clone()),
            vec![holder.clone()],
        ),
        (
            Some(("H", NOW)),
            Err(FamilyFault::Expired),
            Some(holder.clone()),
            vec![expired, holder],
        ),
    ];
    // Use separate paths and matching index rows to isolate the family checks.
    let child = lock_text("c", "h", NOW + 1, Some("p"));
    for format in FORMATS {
        for (parent, admission, mutation, diagnosis) in &cases {
            let mut rows = vec![
                ("jobs/c", child.as_str()),
                ("paths/<h:c.md>", child.as_str()),
            ];
            let record;
            if let Some((holder, expires)) = parent {
                record = lock_text("p", holder, *expires, None);
                rows.extend([
                    ("jobs/p", record.as_str()),
                    ("paths/<h:p.md>", record.as_str()),
                ]);
            }
            let state = state(format, &rows_of(format, &rows));
            let parent_record = state.entries.iter().find_map(|entry| match &entry.record {
                Record::Lock(lock) if lock.job() == "p" => Some(lock),
                _ => None,
            });
            let context = format!("{format}, parent {parent:?}");
            assert_eq!(
                family_admissible("h", parent_record, NOW),
                *admission,
                "{context}"
            );
            let (found_mutation, found_diagnosis) = both_modes(format, &state);
            assert_eq!(found_diagnosis, *diagnosis, "{context}");
            match (found_mutation, mutation) {
                (Ok(()), None) => {}
                (Err(ReadError::Relation(found)), Some(expected)) => {
                    assert_eq!(found, *expected, "{context}");
                }
                (found, expected) => panic!("{context}: mutation {found:?}, expected {expected:?}"),
            }
        }
    }
}

#[test]
fn parent_chains_with_a_cycle_are_found_within_the_bound() {
    let parents = BTreeMap::from([("a", "b"), ("b", "c"), ("c", "a"), ("d", "a"), ("e", "z")]);
    let parent_of = |job: &str| parents.get(job).copied();
    for job in ["a", "b", "c"] {
        assert!(on_parent_cycle(job, parent_of, parents.len()), "{job}");
    }
    assert!(
        !on_parent_cycle("d", parent_of, parents.len()),
        "d leads into a cycle but is not on it"
    );
    assert!(
        !on_parent_cycle("e", parent_of, parents.len()),
        "a missing parent ends the chain"
    );
    // The limit counts parent edges: a self-cycle has one, `a -> b -> c -> a` three.
    assert!(
        !on_parent_cycle("s", |_| Some("s"), 0),
        "no edge is followed at limit 0"
    );
    assert!(
        on_parent_cycle("s", |_| Some("s"), 1),
        "a job that is its own parent"
    );
    assert!(
        !on_parent_cycle("a", parent_of, 2),
        "a three-edge cycle at limit 2"
    );
    assert!(
        on_parent_cycle("a", parent_of, 3),
        "a three-edge cycle at limit 3"
    );
}

#[test]
fn a_parent_with_children_is_found() {
    let locks = [
        lock("p", "h", NOW + 1, None),
        lock("c", "h", NOW + 1, Some("p")),
    ];
    assert!(has_children("p", &locks));
    assert!(!has_children("c", &locks));
}

#[test]
fn semaphore_room_counts_live_weighted_slots_against_capacity() {
    assert!(within_capacity(2, 2), "capacity exactly filled");
    assert!(!within_capacity(3, 2));
    assert!(has_room(1, 1, 2));
    assert!(!has_room(1, 2, 2));
    assert!(
        !has_room(u64::MAX, 1, u64::MAX),
        "an overflowing request has no room"
    );
    let state = state(
        "sha256",
        &rows_of(
            "sha256",
            &[
                (
                    "sem/s/slots/w",
                    "schema: git-locks-slot/2\nsemaphore: s\njob: w\nholder: h\nclaimed: 1\nexpires: 1000001\nacquisition: a\ncount: 3",
                ),
                (
                    "sem/s/slots/x",
                    "schema: git-locks-slot/1\nsemaphore: s\njob: x\nholder: h\nclaimed: 1\nexpires: 1000000\nacquisition: a",
                ),
                (
                    "sem/s/slots/y",
                    "schema: git-locks-slot/1\nsemaphore: s\njob: y\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a",
                ),
            ],
        ),
    );
    let slots = state
        .entries
        .iter()
        .filter_map(|entry| match &entry.record {
            Record::Slot(slot) => Some(slot),
            _ => None,
        });
    assert_eq!(
        live_slot_count(slots, NOW),
        Some(4),
        "3 + 1; the slot expiring now is not live"
    );
}

// ---------------------------------------------------------------- the table in both modes

#[test]
fn both_modes_reach_the_table_verdicts_in_both_formats() {
    for format in FORMATS {
        let hash = |path: &str| blob_oid(format, path.as_bytes());
        for relation in RELATIONS {
            let label = format!("{format} {}", relation.label);
            let state = state(format, &rows_of(format, relation.rows));
            let (mutation, diagnosis) = both_modes(format, &state);
            match (relation.bash, &mutation) {
                (None, Ok(())) => {}
                (Some(bash), Err(error)) => {
                    assert_eq!(error.reason(), "store-read", "{label}");
                    let Some(ReadError::Relation(violation)) = mutation.as_ref().err() else {
                        panic!("{label}: not a relation error: {error:?}");
                    };
                    assert_eq!(violation.to_string(), expand(bash, &hash), "{label}");
                    assert_eq!(
                        error.to_string(),
                        format!("inconsistent state: {}", expand(bash, &hash)),
                        "{label}"
                    );
                }
                (bash, mutation) => panic!("{label}: expected {bash:?}, got {mutation:?}"),
            }
            assert_eq!(codes(&diagnosis), relation.codes, "{label}");
        }
    }
}

#[test]
fn every_bash_refusal_and_doctor_code_has_a_fixture() {
    let refusals = [
        "missing parent",
        "holder differs from parent",
        "cycle through parent",
        "missing or inconsistent path index",
        "orphan or stray path index",
        "overlaps",
        "missing capacity metadata",
        "missing generation",
        "live slots exceed capacity",
    ];
    for refusal in refusals {
        assert!(
            RELATIONS
                .iter()
                .any(|relation| relation.bash.is_some_and(|bash| bash.contains(refusal))),
            "no fixture for {refusal}"
        );
    }
    let mut seen: Vec<&str> = RELATIONS
        .iter()
        .flat_map(|relation| relation.codes.iter().copied())
        .collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen,
        [
            "family-cycle",
            "parent-expired",
            "parent-holder",
            "parent-missing",
            "path-overlap",
            "path-ref-elsewhere",
            "path-ref-missing",
            "path-ref-orphan",
            "path-ref-stray",
            "sem-capacity",
            "sem-gen",
            "sem-meta",
        ]
    );
}

/// `parent-expired` is the one relationship finding that diagnosis reports and
/// mutation accepts: sweep removes the family.
#[test]
fn a_child_of_an_expired_parent_is_the_one_diagnosis_only_finding() {
    let relation = RELATIONS
        .iter()
        .find(|relation| relation.codes == ["parent-expired"])
        .expect("the parent-expired fixture");
    assert_eq!(relation.bash, None);
    for format in FORMATS {
        let (mutation, diagnosis) =
            both_modes(format, &state(format, &rows_of(format, relation.rows)));
        assert_eq!(mutation, Ok(()), "{format}");
        assert_eq!(
            diagnosis,
            [Violation::ParentExpired {
                job: "c".into(),
                parent: "p".into(),
                expires: NOW,
            }],
            "{format}"
        );
    }
    for relation in RELATIONS.iter().filter(|relation| relation.bash.is_none()) {
        assert!(
            relation.codes.iter().all(|code| *code == "parent-expired"),
            "{}: an accepted root has only diagnosis-only findings",
            relation.label
        );
    }
}

#[test]
fn three_independent_violations_are_all_diagnosed_and_the_first_refuses() {
    let relation = RELATIONS
        .iter()
        .find(|relation| relation.codes.len() == 3)
        .expect("the three-violation fixture");
    for format in FORMATS {
        let (mutation, diagnosis) =
            both_modes(format, &state(format, &rows_of(format, relation.rows)));
        assert_eq!(diagnosis.len(), 3, "{format}: {diagnosis:?}");
        assert_eq!(
            mutation,
            Err(ReadError::Relation(diagnosis[0].clone())),
            "{format}"
        );
        assert_eq!(
            diagnosis[0],
            Violation::ParentMissing {
                job: "c".into(),
                parent: "p".into()
            },
            "{format}"
        );
    }
}

#[test]
fn every_job_on_a_cycle_is_diagnosed_and_the_first_refuses() {
    let rows = [
        (
            "jobs/a",
            "schema: git-locks/1\njob: a\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\nparent: b\npaths:\na.md",
        ),
        (
            "paths/<h:a.md>",
            "schema: git-locks/1\njob: a\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\nparent: b\npaths:\na.md",
        ),
        (
            "jobs/b",
            "schema: git-locks/1\njob: b\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\nparent: a\npaths:\nb.md",
        ),
        (
            "paths/<h:b.md>",
            "schema: git-locks/1\njob: b\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\nparent: a\npaths:\nb.md",
        ),
    ];
    let (mutation, diagnosis) = both_modes("sha1", &state("sha1", &rows_of("sha1", &rows)));
    assert_eq!(codes(&diagnosis), ["family-cycle", "family-cycle"]);
    assert_eq!(
        diagnosis,
        [
            Violation::FamilyCycle { job: "a".into() },
            Violation::FamilyCycle { job: "b".into() },
        ]
    );

    // The earlier job enters the cycle at b. Neither that entry point nor
    // the tail may change the first refusal or the order of the cycle members.
    let tail = "schema: git-locks/1\njob: 0\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\nparent: b\npaths:\n0.md";
    let rows_with_tail = [
        rows.as_slice(),
        &[("jobs/0", tail), ("paths/<h:0.md>", tail)],
    ]
    .concat();
    let (mutation_with_tail, diagnosis_with_tail) =
        both_modes("sha1", &state("sha1", &rows_of("sha1", &rows_with_tail)));
    assert_eq!(mutation_with_tail, mutation);
    assert_eq!(diagnosis_with_tail, diagnosis);
    assert_eq!(
        mutation.map_err(|error| error.to_string()),
        Err("inconsistent state: job a: cycle through parent a".to_owned())
    );
}

#[test]
fn the_path_index_check_follows_record_order() {
    let rows = [(
        "jobs/j",
        "schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\npaths:\nz.md\na.md",
    )];
    let (mutation, diagnosis) = both_modes("sha1", &state("sha1", &rows_of("sha1", &rows)));
    assert_eq!(
        mutation.map_err(|error| error.to_string()),
        Err("inconsistent state: job j: missing or inconsistent path index for 'z.md'".to_owned())
    );
    assert_eq!(codes(&diagnosis), ["path-ref-missing", "path-ref-missing"]);
}

#[test]
fn a_store_without_a_root_has_no_violations() {
    let (mutation, diagnosis) = both_modes("sha1", &State::default());
    assert_eq!(mutation, Ok(()));
    assert!(diagnosis.is_empty());
}

// ---------------------------------------------------------------- property

/// Random roots built from a small vocabulary, so that families, shared
/// paths, prefixes, damaged path indexes and semaphores collide often.
fn random_rows(random: &mut Bytes, format: &str) -> Vec<(String, Vec<u8>)> {
    const JOBS: [&str; 5] = ["a", "b", "c", "A", "d"];
    const PATHS: [&str; 6] = ["src/", "src/x.md", "src/x/", "docs/a.md", "a", "a/"];
    const EXPIRES: [u64; 4] = [NOW - 1, NOW, NOW + 1, 2_000_000];
    let hash = |path: &str| blob_oid(format, path.as_bytes());
    // Half the roots are tidy: no shared path, an intact path index and a
    // complete semaphore, so families, overlaps and capacity decide them.
    let tidy = random.below(2) == 0;
    let mut used: Vec<&str> = Vec::new();
    let mut rows: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut records = Vec::new();
    for job in JOBS {
        if random.below(4) == 0 {
            continue;
        }
        let holder = ["h", "H"][random.below(2)];
        let expires = EXPIRES[random.below(EXPIRES.len())];
        let parent = if random.below(3) == 0 {
            format!("parent: {}\n", JOBS[random.below(JOBS.len())])
        } else {
            String::new()
        };
        let mut paths: Vec<&str> = (0..=random.below(2))
            .map(|_| PATHS[random.below(PATHS.len())])
            .collect();
        paths.dedup();
        if tidy {
            paths.retain(|path| !used.contains(path));
            if paths.is_empty() {
                continue;
            }
            used.extend(&paths);
        }
        let text = format!(
            "schema: git-locks/1\njob: {job}\nholder: {holder}\nclaimed: 1\nexpires: {expires}\nacquisition: a\n{parent}paths:\n{}",
            paths.join("\n")
        );
        rows.insert(format!("jobs/{job}"), text.clone().into_bytes());
        records.push((paths, text));
    }
    for (paths, text) in &records {
        for path in paths {
            match if tidy { 2 } else { random.below(8) } {
                0 => {}
                1 => {
                    let (_, other) = &records[random.below(records.len())];
                    rows.insert(format!("paths/{}", hash(path)), other.clone().into_bytes());
                }
                _ => {
                    rows.insert(format!("paths/{}", hash(path)), text.clone().into_bytes());
                }
            }
        }
    }
    if !tidy && random.below(6) == 0 {
        rows.insert(
            format!("paths/{}", hash("ghost.md")),
            b"schema: git-locks/1\njob: ghost\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\npaths:\nghost.md".to_vec(),
        );
    }
    if random.below(2) == 0 {
        if tidy || random.below(5) != 0 {
            let capacity = 1 + random.below(3);
            rows.insert(
                "sem/s/meta".into(),
                format!("schema: git-locks-sem/1\nsemaphore: s\ncapacity: {capacity}\ncreated: 1")
                    .into_bytes(),
            );
        }
        if tidy || random.below(5) != 0 {
            rows.insert("sem/s/gen".into(), b"generation 1 1 1".to_vec());
        }
        for job in JOBS.iter().take(random.below(4)) {
            let expires = EXPIRES[random.below(EXPIRES.len())];
            let (schema, count) = if random.below(3) == 0 {
                (
                    "git-locks-slot/2",
                    format!("\ncount: {}", 2 + random.below(2)),
                )
            } else {
                ("git-locks-slot/1", String::new())
            };
            rows.insert(
                format!("sem/s/slots/{job}"),
                format!("schema: {schema}\nsemaphore: s\njob: {job}\nholder: h\nclaimed: 1\nexpires: {expires}\nacquisition: a{count}").into_bytes(),
            );
        }
    }
    rows.into_iter().collect()
}

#[test]
fn mutation_refuses_exactly_when_diagnosis_finds_more_than_parent_expired() {
    let mut random = Bytes(0x2545_F491_4F6C_DD1D);
    let mut refused = 0;
    let mut accepted = 0;
    let mut expired_only = 0;
    for round in 0..3_000 {
        let format = FORMATS[round % 2];
        let state = state(format, &random_rows(&mut random, format));
        let (mutation, diagnosis) = both_modes(format, &state);
        let blocking = diagnosis
            .iter()
            .any(|violation| !violation.diagnosis_only());
        assert_eq!(mutation.is_err(), blocking, "round {round}: {diagnosis:?}");
        if blocking {
            refused += 1;
        } else {
            accepted += 1;
            if !diagnosis.is_empty() {
                expired_only += 1;
            }
        }
    }
    assert!(
        refused > 100 && accepted > 100 && expired_only > 10,
        "the generator must reach every verdict: {refused} refused, {accepted} accepted, {expired_only} with only parent-expired"
    );
}

// ---------------------------------------------------------------- single sourcing

/// Binary operators whose operands the expiry detector inspects, longest first.
const OPERATORS: [&str; 7] = ["<=", ">=", "==", "!=", "<", ">", "-"];

/// Comparison, ordering and subtraction methods whose receiver or arguments the
/// expiry detector inspects.
const METHODS: [&str; 18] = [
    "gt",
    "lt",
    "ge",
    "le",
    "eq",
    "ne",
    "cmp",
    "partial_cmp",
    "max",
    "min",
    "clamp",
    "checked_sub",
    "saturating_sub",
    "wrapping_sub",
    "overflowing_sub",
    "sub",
    "abs_diff",
    "sub_assign",
];

/// Rust source with comments removed and every string and character literal
/// emptied, so that neither can hide or fake an operator or a name.
fn code_only(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            // Block comments nest.
            let mut depth = 0_usize;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            out.push(' ');
        } else if c == 'r'
            && matches!(next, Some('"' | '#'))
            && (!is_ident(chars.get(i.wrapping_sub(1)))
                || (matches!(chars.get(i.wrapping_sub(1)), Some('b' | 'c'))
                    && !is_ident(chars.get(i.wrapping_sub(2)))))
        {
            // A raw string: r"...", r#"..."#, br"...", cr"..." and so on.
            let mut hashes = 0;
            let mut j = i + 1;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                j += 1;
                let closing: Vec<char> = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                while j < chars.len() && !chars[j..].starts_with(&closing) {
                    j += 1;
                }
                i = j + closing.len();
                out.push_str("\"\"");
            } else {
                out.push(c);
                i += 1;
            }
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            out.push_str("\"\"");
        } else if c == '\'' && (chars.get(i + 2) == Some(&'\'') || next == Some('\\')) {
            // A character literal; a lifetime such as 'a has no closing quote.
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            out.push_str("' '");
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn is_ident(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || *c == '_')
}

/// Whether `operand` names `expires` as a whole identifier.
fn names_expiry(operand: &[char]) -> bool {
    let word: Vec<char> = "expires".chars().collect();
    operand.windows(word.len()).enumerate().any(|(at, window)| {
        window == word.as_slice()
            && !is_ident(operand.get(at.wrapping_sub(1)))
            && !is_ident(operand.get(at + word.len()))
    })
}

/// The operand that ends just before `end`, stopping at statement and
/// expression boundaries outside balanced groups.
fn left_operand(chars: &[char], end: usize) -> usize {
    let mut depth = 0_usize;
    let mut i = end;
    while i > 0 {
        let c = chars[i - 1];
        let before = if i >= 2 { Some(chars[i - 2]) } else { None };
        match c {
            '}' if depth == 0 => {
                // A closing brace directly before the operator, or before a
                // postfix operation, belongs to this operand. Otherwise it
                // ends an earlier block, for example `if ... {} if a < b`.
                let after = skip_spaces(chars, i);
                if after < end && !matches!(chars[after], '.' | '?') {
                    return i;
                }
                depth += 1;
            }
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' | ',' | ';' if depth == 0 => return i,
            '(' | '[' | '{' => depth -= 1,
            '&' | '|' if depth == 0 && before == Some(c) => return i,
            '>' if depth == 0 && matches!(before, Some('-' | '=')) => return i,
            '=' if depth == 0
                && !matches!(before, Some('<' | '>' | '=' | '!'))
                && chars.get(i) != Some(&'=') =>
            {
                return i;
            }
            _ => {}
        }
        i -= 1;
    }
    0
}

/// The operand that starts at `start`, stopping at statement and expression
/// boundaries outside balanced groups. A leading brace starts a block operand;
/// a top-level brace after that operand starts a separate body.
fn right_operand(chars: &[char], start: usize) -> usize {
    let mut depth = 0_usize;
    let mut i = start;
    // The `=` right after the `-` under inspection belongs to `-=`.
    let first = if chars.get(start) == Some(&'=') && chars[start - 1] == '-' {
        start + 1
    } else {
        start
    };
    let block_start = skip_spaces(chars, first);
    while i < chars.len() {
        let c = chars[i];
        let before = if i > 0 { Some(chars[i - 1]) } else { None };
        let after = chars.get(i + 1).copied();
        match c {
            '{' if depth == 0 && i != block_start => return i,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' | ',' | ';' if depth == 0 => return i,
            '}' if depth == 1
                && chars.get(block_start) == Some(&'{')
                && !matches!(chars.get(skip_spaces(chars, i + 1)), Some('.' | '?')) =>
            {
                return i + 1;
            }
            ')' | ']' | '}' => depth -= 1,
            '&' | '|' if depth == 0 && after == Some(c) => return i,
            '=' if depth == 0
                && !matches!(before, Some('<' | '>' | '=' | '!'))
                && !(i == start && before == Some('-'))
                && after != Some('=') =>
            {
                return i;
            }
            _ => {}
        }
        i += 1;
    }
    chars.len()
}

/// Find the end of a turbofish and the constant expressions inside it.
/// Grouped parentheses, brackets and braces can contain non-generic `>` tokens.
fn turbofish(chars: &[char], at: usize) -> Option<(usize, Vec<std::ops::Range<usize>>)> {
    if !chars.get(at..)?.starts_with(&[':', ':']) {
        return None;
    }
    let open = skip_spaces(chars, at + 2);
    if chars.get(open) != Some(&'<') {
        return None;
    }
    let mut depth = 1_usize;
    let mut groups = Vec::new();
    let mut expressions = Vec::new();
    let mut expression = None;
    for (i, &c) in chars.iter().enumerate().skip(open + 1) {
        match c {
            '(' => groups.push(')'),
            '[' => groups.push(']'),
            '{' => {
                groups.push('}');
                if expression.is_none() {
                    expression = Some((groups.len(), i + 1));
                }
            }
            ';' if groups.last() == Some(&']') && expression.is_none() => {
                expression = Some((groups.len(), i + 1));
            }
            ')' | ']' | '}' if groups.last() == Some(&c) => {
                if let Some((level, start)) = expression
                    && level == groups.len()
                {
                    expressions.push(start..i);
                    expression = None;
                }
                groups.pop();
            }
            '<' if groups.is_empty() => depth += 1,
            '>' if groups.is_empty() && chars[i - 1] != '-' => {
                depth -= 1;
                if depth == 0 {
                    return Some((i + 1, expressions));
                }
            }
            _ => {}
        }
    }
    None
}

fn skip_spaces(chars: &[char], mut at: usize) -> usize {
    while chars.get(at) == Some(&' ') {
        at += 1;
    }
    at
}

/// Remove generic arguments before inspecting operands. Scan const blocks and
/// array lengths separately so a real comparison within a type is still found.
fn expressions_without_turbofish(code: &str) -> Vec<String> {
    let mut pending = vec![code.chars().collect::<Vec<_>>()];
    let mut expressions = Vec::new();
    while let Some(mut chars) = pending.pop() {
        let mut i = 0;
        while i < chars.len() {
            if let Some((end, constants)) = turbofish(&chars, i) {
                pending.extend(constants.into_iter().map(|range| chars[range].to_vec()));
                chars[i..end].fill(' ');
                i = end;
            } else {
                i += 1;
            }
        }
        expressions.push(chars.into_iter().collect());
    }
    expressions
}

/// The index of the `)` that closes the `(` at `open`, or the end of `chars`.
fn matching_close(chars: &[char], open: usize) -> usize {
    let mut depth = 0_usize;
    for (i, c) in chars.iter().enumerate().skip(open) {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth <= 1 => return i,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    chars.len()
}

/// The operator at `i` in `chars`, if one starts there: `->`, `=>`, shifts and
/// compound assignments other than `-=` are not comparisons.
fn operator_at(chars: &[char], i: usize) -> Option<&'static str> {
    let before = if i > 0 { Some(chars[i - 1]) } else { None };
    let after = chars.get(i + 1).copied();
    let op = OPERATORS.into_iter().find(|op| {
        op.chars()
            .enumerate()
            .all(|(k, c)| chars.get(i + k) == Some(&c))
    })?;
    let rejected = match op {
        "<" | ">" => {
            matches!(before, Some('-' | '=' | '<' | '>')) || matches!(after, Some('<' | '>'))
        }
        "-" => after == Some('>'),
        "==" => before == Some('='),
        _ => matches!(before, Some('<' | '>' | '=' | '!')),
    };
    (!rejected).then_some(op)
}

/// A `>` before a brace can end a declaration's type. Match its angles and
/// look for the declaration, so an earlier comparison in a tuple or boolean
/// expression cannot claim the brace of a later comparison.
fn ends_declaration_type(chars: &[char], end: usize) -> bool {
    let mut depth = 0_usize;
    let mut angles = 1_usize;
    for (i, &c) in chars[..end].iter().enumerate().rev() {
        match c {
            '}' if depth == 0 => return false,
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' | ';' if depth == 0 => return false,
            '(' | '[' | '{' => depth -= 1,
            '>' if depth == 0 && chars.get(i.wrapping_sub(1)) != Some(&'-') => angles += 1,
            '<' if depth == 0 => {
                angles -= 1;
                if angles == 0 {
                    let prefix: String = chars[..i]
                        .rsplit(|c| matches!(c, '{' | '}' | ';'))
                        .next()
                        .unwrap_or_default()
                        .iter()
                        .collect();
                    return prefix.split(|c| !is_ident(Some(&c))).any(|word| {
                        matches!(word, "fn" | "impl" | "trait" | "struct" | "enum" | "union")
                    });
                }
            }
            _ => {}
        }
    }
    false
}

/// The comparisons, ordering calls and subtractions in Rust source `text`
/// whose operand, receiver or argument names `expires`, each as its
/// whitespace-collapsed expression.
fn expires_comparisons(text: &str) -> Vec<String> {
    let code = code_only(text);
    let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found = Vec::new();
    for expression in expressions_without_turbofish(&code) {
        let chars: Vec<char> = expression.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if let Some(op) = operator_at(&chars, i) {
                let right = i + op.len();
                if !(op == ">"
                    && chars.get(skip_spaces(&chars, right)) == Some(&'{')
                    && ends_declaration_type(&chars, i))
                {
                    let from = left_operand(&chars, i);
                    let to = right_operand(&chars, right);
                    if names_expiry(&chars[from..i]) || names_expiry(&chars[right..to]) {
                        found.push(chars[from..to].iter().collect::<String>().trim().to_owned());
                    }
                }
                i += op.len();
                continue;
            }
            let method = METHODS.into_iter().find_map(|name| {
                let matched = !is_ident(chars.get(i.wrapping_sub(1)))
                    && name
                        .chars()
                        .enumerate()
                        .all(|(k, c)| chars.get(i + k) == Some(&c));
                let open = skip_spaces(&chars, i + name.len());
                (matched && chars.get(open) == Some(&'(')).then_some(open)
            });
            if let Some(open) = method {
                let from = left_operand(&chars, i);
                let close = matching_close(&chars, open);
                if names_expiry(&chars[from..i]) || names_expiry(&chars[open + 1..close]) {
                    let end = (close + 1).min(chars.len());
                    found.push(
                        chars[from..end]
                            .iter()
                            .collect::<String>()
                            .trim()
                            .to_owned(),
                    );
                }
                i = open;
                continue;
            }
            i += 1;
        }
    }
    found
}

#[test]
fn the_expiry_detector_finds_block_operands() {
    let missed: Vec<_> = [
        (
            "let live = now < { audit(); lock.expires() };",
            "now < { audit(); lock.expires() }",
        ),
        ("{ lock.expires() } > now;", "{ lock.expires() } > now"),
        (
            "if now < { audit(); { lock.expires() } } { notify() }",
            "if now < { audit(); { lock.expires() } }",
        ),
        (
            "check::<Option<Vec<u64>>>({ now < { lock.expires() } });",
            "now < { lock.expires() }",
        ),
        (
            "(attempts < limit, now > { lock.expires() })",
            "now > { lock.expires() }",
        ),
        (
            "attempts < limit && now > { lock.expires() }",
            "now > { lock.expires() }",
        ),
        (
            "if now < { get_lock() }.expires() { notify() }",
            "if now < { get_lock() }.expires()",
        ),
        (
            "remaining -= { lock.expires() };",
            "remaining -= { lock.expires() }",
        ),
        (
            "u64::max(now, { audit(); lock.expires() });",
            "u64::max(now, { audit(); lock.expires() })",
        ),
        (
            "{ get_lock().expires() }.max(now);",
            "{ get_lock().expires() }.max(now)",
        ),
    ]
    .into_iter()
    .filter(|(text, expected)| expires_comparisons(text) != [*expected])
    .collect();
    assert!(missed.is_empty(), "missed block operands: {missed:?}");
}

#[test]
fn the_expiry_detector_keeps_control_bodies_outside_operand_boundaries() {
    for unrelated in [
        "if now < limit { lock.expires(); }",
        "if now < { retries } { lock.expires(); }",
        "if enabled { lock.expires(); } if retries > 0 { audit(); }",
        "if enabled { lock.expires(); } (retries + 1) > 0;",
        "let n = { audit(lock.expires()); 1 }; now < limit;",
        "fn f() -> Result<(), Error> { audit(lock.expires()); Ok(()) }",
    ] {
        let found = expires_comparisons(unrelated);
        assert!(found.is_empty(), "{unrelated}: {found:?}");
    }
}

#[test]
fn the_expiry_detector_distinguishes_turbofish_from_comparisons() {
    let false_positives: Vec<_> = [
        "Some::<u64>(expires)",
        "parse::<u64>(expires)",
        "module::parse::<Option<Vec<u64>>>(expires)",
        "parse::<fn() -> u64>(expires)",
        "parse :: <u64>(expires)",
        "parse::<[u64; 4]>(expires)",
        "parse::<{ 4 }>(expires)",
    ]
    .into_iter()
    .filter(|spelling| !expires_comparisons(spelling).is_empty())
    .collect();
    assert!(false_positives.is_empty(), "{false_positives:?}");

    for spelling in [
        "expires.max::<u64>(now)",
        "expires.max :: <u64> (now)",
        "parse::<u64>(expires) > now",
        "parse::<u64>(expires > now)",
        "expires.max::<[u64; 4]>(now)",
        "parse::<{ expires > now }>(other)",
        "parse::<[u64; (expires > now) as usize]>(other)",
    ] {
        assert_eq!(expires_comparisons(spelling).len(), 1, "{spelling}");
    }
}

#[test]
fn the_expiry_detector_finds_comparisons_of_an_expiry_and_nothing_else() {
    assert_eq!(
        expires_comparisons("if lock.expires()\n    > now {\n}"),
        ["if lock.expires() > now"],
        "a comparison spread over lines"
    );
    for spelling in [
        "a.expires().cmp(&now);",
        "a.expires().partial_cmp(&now);",
        "let live = expires == now;",
        "let live = expires != now;",
        "if lock.expires() < now {",
        "if now >= lock.expires() {",
        "let live = expires <= now;",
        "let ttl = expires - now;",
        "assert!(expires>now);",
        "assert!(now<expires);",
        "expires.gt(&now);",
        "expires.lt(&now);",
        "expires.ge(&now);",
        "expires.le(&now);",
        "expires.eq(&now);",
        "expires.ne(&now);",
        "u64::max(expires, now);",
        "std::cmp::min(expires, now);",
        "expires.clamp(now, now);",
        "expires.checked_sub(now);",
        "expires.saturating_sub(now);",
        "expires.wrapping_sub(now);",
        "expires.overflowing_sub(now);",
        "expires.abs_diff(now);",
        "remaining -= expires;",
        "x = a - b -= expires;",
        "expires -= now;",
        "expires.sub(now);",
        "Sub::sub(now, expires);",
        "expires.max::<u64>(now);",
        "expires.max::<fn() -> u64>(now);",
        "u64::max::<fn() -> u64>(now, expires);",
        "u64::min::<>(now, expires);",
        "remaining.sub_assign(expires);",
        "SubAssign::sub_assign(&mut remaining, expires);",
        "u64::max(now, expires);",
        "std::cmp::min(now, lock.expires());",
        "now.clamp(now, expires);",
        "Ord::cmp(&now, &expires);",
        r#"let s = br"\"; let late = expires > now;"#,
        "/* a /* b */ c */ let late = expires > now;",
    ] {
        assert_eq!(expires_comparisons(spelling).len(), 1, "{spelling}");
    }
    for unrelated in [
        "Some(expires) => expires,",
        "pub const fn expires(&self) -> u64 {",
        "pub fn expires(&self) -> Option<u64> {",
        "// expires > now\n",
        "/* expires > now */",
        "let info = (lock.expires(), retries > 0);",
        "let x = rexp <= at && expires;",
        r#"let text = "expires > now";"#,
        "let expires_at = deadline > now;",
        "let late = parent_expires > now;",
        "let s = subtotal(expires);",
        "let m = maximum(lock.expires());",
        "let v: Option<u64> = lock.expires();",
        "let v: Vec<u64> = vec![expires];",
        "/* a /* b */ expires > now */",
        "let width = '>' ; let e = expires;",
        "let f = u64::max::<>;",
        "let pair = (u64::max::<u64>, expires);",
    ] {
        assert!(
            expires_comparisons(unrelated).is_empty(),
            "{unrelated}: {:?}",
            expires_comparisons(unrelated)
        );
    }
}

/// Every `.rs` file under `directory`, at any depth.
fn rust_files(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory).expect("read a source directory") {
        let path = entry.expect("a source entry").path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn no_module_but_predicates_compares_an_expiry() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rust_files(&source);
    for path in &files {
        let text = fs::read_to_string(path).expect("read a source file");
        let found = expires_comparisons(&text);
        if path.file_name().is_some_and(|name| name == "predicates.rs") {
            // The one definition of liveness, the integer bound of the one
            // definition of a new expiry (`lease_expiry`), and the time left.
            assert_eq!(
                found,
                [
                    "expires > now",
                    "Some(expires) if expires <= INTEGER_MAX",
                    "expires.saturating_sub(now)"
                ],
                "the definitions of liveness, of a new expiry and of the time left"
            );
        } else {
            assert!(
                found.is_empty(),
                "{} compares an expiry outside the predicates module: {found:?}",
                path.display()
            );
        }
    }
    assert!(files.len() >= 6, "src has the crate's modules: {files:?}");
}

#[test]
fn the_predicates_module_forbids_printing_exit_panics_and_unchecked_arithmetic() {
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/predicates.rs"))
        .expect("read predicates.rs");
    let attribute = text
        .split_once("#![forbid(")
        .and_then(|(_, rest)| rest.split_once(")]"))
        .map(|(lints, _)| lints)
        .expect("a module-level forbid attribute, which no item-level allow can override");
    let lints: Vec<&str> = attribute
        .split(',')
        .map(str::trim)
        .filter(|lint| !lint.is_empty())
        .collect();
    for lint in [
        "clippy::print_stdout",
        "clippy::print_stderr",
        "clippy::dbg_macro",
        "clippy::exit",
        "clippy::panic",
        "clippy::unwrap_used",
        "clippy::expect_used",
        "clippy::indexing_slicing",
        "clippy::string_slice",
        "clippy::unreachable",
        "clippy::arithmetic_side_effects",
    ] {
        assert!(
            lints.contains(&lint),
            "predicates.rs must forbid {lint}: {lints:?}"
        );
    }
}
