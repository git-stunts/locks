//! The claim planner on states built in memory, in both hash formats. This is
//! the test seam git-stunts/locks#81 asked for: a planner called on a prepared
//! snapshot, asserted on its transition plan and decisions, without a process
//! exit. `tests/support/claims.rs` pairs each refusal fixture with the Bash
//! line, which `tests/read_state.rs` checks against the Bash reference. The
//! expected plans below are written out by hand, independent of the planner.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use git_locks_core::{
    After, ClaimRequest, Decision, Grant, PlanConflict, PlanError, Planned, Refusal, State,
    Transition, decode, plan_batch, plan_claim, validate_relations,
};

mod support {
    pub mod claims;
    pub mod locks;
    pub mod objects;
    pub mod random;
    pub mod rust_source;
}
use support::claims::{CASES, Claim, NOW, TTL};
use support::locks::{Lock, rows};
use support::objects::{FORMATS, blob_oid, snapshot};
use support::random::Bytes;
use support::rust_source::{code_only, is_ident};

/// A decoded state holding `locks`.
fn state(format: &str, locks: &[Lock]) -> State {
    let rows = rows(locks, |path| blob_oid(format, path.as_bytes()));
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, record)| (name.as_str(), record.as_bytes()))
        .collect();
    decode(&snapshot(format, &rows)).unwrap_or_else(|error| panic!("{format}: {error}"))
}

fn request(claim: &Claim) -> ClaimRequest {
    ClaimRequest {
        job: claim.job.to_owned(),
        holder: claim.holder.to_owned(),
        expires: NOW + TTL,
        parent: claim.parent.map(str::to_owned),
        note: None,
        acquisition: format!("q-{}", claim.job),
        paths: claim.paths.iter().map(|path| (*path).to_owned()).collect(),
    }
}

fn plan(format: &str, state: &State, requests: &[ClaimRequest]) -> Planned {
    plan_batch(state, requests, NOW, |bytes| blob_oid(format, bytes))
        .unwrap_or_else(|error| panic!("{format}: {error}"))
}

/// A JSON string of fixture text, which needs no escapes.
fn json(text: &str) -> String {
    assert!(
        !text.contains(['"', '\\']) && !text.chars().any(char::is_control),
        "fixture text needs no JSON escapes: {text:?}"
    );
    format!("\"{text}\"")
}

/// The Bash refusal line (`lib/070-refusals.sh`) a refusal stands for.
fn line(refusal: &Refusal) -> String {
    let via = |via: &Option<String>| {
        via.as_deref()
            .map_or_else(String::new, |via| format!(",\"via\":{}", json(via)))
    };
    match refusal {
        Refusal::Held {
            path,
            holder,
            note,
            job,
            via: by,
            expires,
        } => format!(
            r#"{{"event":"refused","path":{},"holder":{}{},"job":{}{},"expires":{expires}}}"#,
            json(path),
            json(holder),
            note.as_deref()
                .map_or_else(String::new, |note| format!(",\"note\":{}", json(note))),
            json(job),
            via(by),
        ),
        Refusal::Duplicate { path, via: by } => format!(
            r#"{{"event":"refused","reason":"duplicate","path":{}{}}}"#,
            json(path),
            via(by)
        ),
        Refusal::Parent {
            job,
            parent,
            detail,
        } => format!(
            r#"{{"event":"refused","reason":"parent","job":{},"parent":{},"detail":"{}"}}"#,
            json(job),
            json(parent),
            detail.as_str()
        ),
    }
}

// ---------------------------------------------------------------- refusals

/// Every refusal fixture yields the table's Bash lines, a decision for every
/// claim, and an empty plan.
#[test]
fn each_bash_refusal_has_a_fixture_with_the_matching_decision_and_an_empty_plan() {
    for format in FORMATS {
        for case in CASES {
            let label = format!("{format} {}", case.label);
            let state = state(format, case.locks);
            let requests: Vec<ClaimRequest> = case.claims.iter().map(request).collect();
            let planned = plan(format, &state, &requests);
            assert_eq!(planned.decisions.len(), case.claims.len(), "{label}");
            for (decision, expected) in planned.decisions.iter().zip(case.refusals) {
                match decision {
                    Decision::Granted(_) => assert!(expected.is_empty(), "{label}: granted"),
                    Decision::Refused(refusals) => {
                        let lines: Vec<String> = refusals.iter().map(line).collect();
                        assert_eq!(lines, *expected, "{label}");
                    }
                }
            }
            assert!(!planned.granted(), "{label}: every case refuses a claim");
            assert_eq!(
                planned.plan.transitions().count(),
                0,
                "{label}: no transitions"
            );
            assert!(planned.blobs.is_empty(), "{label}: no blobs");
            assert_eq!(planned.plan.observed_root(), state.root.as_deref());
        }
    }
}

#[test]
fn a_batch_with_one_refused_claim_decides_every_claim_and_plans_nothing() {
    let format = "sha1";
    let state = state(format, &[]);
    let requests = [
        request(&Claim {
            job: "j1",
            holder: "h",
            parent: None,
            paths: &["a.md", "b.md"],
        }),
        request(&Claim {
            job: "j2",
            holder: "h",
            parent: None,
            paths: &["b.md"],
        }),
        request(&Claim {
            job: "j3",
            holder: "h",
            parent: None,
            paths: &["c.md"],
        }),
    ];
    let planned = plan(format, &state, &requests);
    assert!(matches!(&planned.decisions[0], Decision::Granted(grant) if grant.job == "j1"));
    assert_eq!(
        planned.decisions[1],
        Decision::Refused(vec![Refusal::Duplicate {
            path: "b.md".into(),
            via: None
        }])
    );
    assert!(matches!(&planned.decisions[2], Decision::Granted(grant) if grant.job == "j3"));
    assert_eq!(planned.plan.transitions().count(), 0);
    assert!(planned.blobs.is_empty());
}

// ---------------------------------------------------------------- plans

fn write(oid: &str) -> After {
    After::Write(oid.to_owned())
}

fn transition(before: Option<&str>, after: After) -> Transition {
    Transition {
        before: before.map(str::to_owned),
        after,
    }
}

/// The planned transitions, in first-statement order, with entry names as text.
fn transitions(planned: &Planned) -> Vec<(String, Transition)> {
    planned
        .plan
        .transitions()
        .map(|(entry, transition)| {
            (
                String::from_utf8(entry.to_vec()).expect("UTF-8 entry"),
                transition.clone(),
            )
        })
        .collect()
}

/// The one granted claim of `planned`.
fn grant(planned: &Planned) -> &Grant {
    match planned.decisions.as_slice() {
        [Decision::Granted(grant)] => grant,
        other => panic!("not one grant: {other:?}"),
    }
}

/// The record text of a new claim at `NOW`, as `record_text` writes it.
fn record(job: &str, parent: Option<&str>, family: u64, paths: &str) -> String {
    let parent = parent.map_or_else(String::new, |parent| format!("parent: {parent}\n"));
    format!(
        "schema: git-locks/1\njob: {job}\nholder: h\nclaimed: 1000000\nexpires: 1001000\n{parent}family: {family}\nacquisition: q-{job}\npaths:\n{paths}\n"
    )
}

fn single(
    job: &'static str,
    parent: Option<&'static str>,
    paths: &'static [&'static str],
) -> ClaimRequest {
    request(&Claim {
        job,
        holder: "h",
        parent,
        paths,
    })
}

#[test]
fn a_free_path_is_claimed_with_its_path_and_job_entries() {
    for format in FORMATS {
        let hash = |text: &str| blob_oid(format, text.as_bytes());
        let planned = plan(format, &state(format, &[]), &[single("j", None, &["a.md"])]);
        let text = record("j", None, 0, "a.md");
        let new = hash(&text);
        assert_eq!(
            transitions(&planned),
            [
                (
                    format!("paths/{}", hash("a.md")),
                    transition(None, write(&new))
                ),
                ("jobs/j".to_owned(), transition(None, write(&new))),
            ]
        );
        assert_eq!(
            planned.blobs,
            BTreeMap::from([(new.clone(), text.into_bytes())])
        );
        assert_eq!(
            grant(&planned),
            &Grant {
                job: "j".into(),
                holder: "h".into(),
                note: None,
                claimed: NOW,
                expires: NOW + TTL,
                parent: None,
                paths: vec!["a.md".into()],
                record: new,
                acquisition: "q-j".into(),
            }
        );
    }
}

#[test]
fn a_prefix_claim_verifies_the_prefixes_above_and_moves_each_directory_entry() {
    for format in FORMATS {
        let hash = |text: &str| blob_oid(format, text.as_bytes());
        let state = state(
            format,
            &[Lock {
                job: "d",
                holder: "h",
                expires: 2_000_000,
                parent: None,
                note: None,
                paths: &["docs/a.md", "src"],
            }],
        );
        let planned = plan(format, &state, &[single("j", None, &["src/x/"])]);
        let new = hash(&record("j", None, 0, "src/x/"));
        assert_eq!(
            transitions(&planned),
            [
                (
                    format!("paths/{}", hash("src/x/")),
                    transition(None, write(&new))
                ),
                (
                    format!("paths/{}", hash("src/")),
                    transition(None, After::Verify)
                ),
                (
                    format!("dirs/{}", hash("src/")),
                    transition(None, write(&new))
                ),
                (
                    format!("dirs/{}", hash("src/x/")),
                    transition(None, write(&new))
                ),
                ("jobs/j".to_owned(), transition(None, write(&new))),
            ],
            "{format}: the file key src does not cover the prefix src/x/"
        );
    }
}

#[test]
fn a_same_job_reclaim_rewrites_its_entries_and_drops_paths_it_no_longer_lists() {
    for format in FORMATS {
        let hash = |text: &str| blob_oid(format, text.as_bytes());
        let old = Lock {
            job: "j",
            holder: "h",
            expires: 2_000_000,
            parent: None,
            note: None,
            paths: &["a.md", "b.md"],
        };
        let before = hash(&old.text());
        let planned = plan(
            format,
            &state(format, &[old]),
            &[single("j", None, &["c.md", "a.md", "a.md"])],
        );
        let new = hash(&record("j", None, 0, "a.md\nc.md"));
        assert_eq!(
            transitions(&planned),
            [
                (
                    format!("paths/{}", hash("a.md")),
                    transition(Some(&before), write(&new))
                ),
                (
                    format!("paths/{}", hash("c.md")),
                    transition(None, write(&new))
                ),
                ("jobs/j".to_owned(), transition(Some(&before), write(&new))),
                (
                    format!("paths/{}", hash("b.md")),
                    transition(Some(&before), After::Delete)
                ),
            ]
        );
    }
}

/// The re-claim `plan_claim` performs at `lib/090-claim-planning.sh:281`: an
/// expired lock in the way is terminated with its descendants, and the wanted
/// path it held is redirected from the planned delete to the new record. A
/// plain `Plan::set` cannot turn that delete into a write.
#[test]
fn a_path_of_an_expired_lock_passes_to_the_new_record_through_redirect() {
    for format in FORMATS {
        let hash = |text: &str| blob_oid(format, text.as_bytes());
        let expired = Lock {
            job: "x",
            holder: "other",
            expires: NOW,
            parent: None,
            note: None,
            paths: &["a.md"],
        };
        let child = Lock {
            job: "y",
            holder: "other",
            expires: 2_000_000,
            parent: Some("x"),
            note: None,
            paths: &["y.md"],
        };
        let (x, y) = (hash(&expired.text()), hash(&child.text()));
        let planned = plan(
            format,
            &state(format, &[expired, child]),
            &[single("j", None, &["a.md"])],
        );
        let new = hash(&record("j", None, 0, "a.md"));
        assert_eq!(
            transitions(&planned),
            [
                ("jobs/j".to_owned(), transition(None, write(&new))),
                ("jobs/x".to_owned(), transition(Some(&x), After::Delete)),
                (
                    format!("paths/{}", hash("a.md")),
                    transition(Some(&x), write(&new))
                ),
                ("jobs/y".to_owned(), transition(Some(&y), After::Delete)),
                (
                    format!("paths/{}", hash("y.md")),
                    transition(Some(&y), After::Delete)
                ),
            ]
        );
    }
}

#[test]
fn a_child_under_a_live_parent_moves_the_parent_family_generation_once() {
    for format in FORMATS {
        let hash = |text: &str| blob_oid(format, text.as_bytes());
        let parent = Lock {
            job: "p",
            holder: "h",
            expires: 2_000_000,
            parent: None,
            note: Some("n"),
            paths: &["p.md"],
        };
        let before = hash(&parent.text());
        let bumped = hash(
            "schema: git-locks/1\njob: p\nholder: h\nclaimed: 1\nexpires: 2000000\nfamily: 1\nacquisition: a-p\nnote: n\npaths:\np.md\n",
        );
        let planned = plan(
            format,
            &state(format, &[parent]),
            &[
                single("c", Some("p"), &["c.md"]),
                single("d", Some("p"), &["d.md"]),
            ],
        );
        let (c, d) = (
            hash(&record("c", Some("p"), 0, "c.md")),
            hash(&record("d", Some("p"), 0, "d.md")),
        );
        assert_eq!(
            transitions(&planned),
            [
                (
                    "jobs/p".to_owned(),
                    transition(Some(&before), write(&bumped))
                ),
                (
                    format!("paths/{}", hash("p.md")),
                    transition(Some(&before), write(&bumped))
                ),
                (
                    format!("paths/{}", hash("c.md")),
                    transition(None, write(&c))
                ),
                ("jobs/c".to_owned(), transition(None, write(&c))),
                (
                    format!("paths/{}", hash("d.md")),
                    transition(None, write(&d))
                ),
                ("jobs/d".to_owned(), transition(None, write(&d))),
            ]
        );
    }
}

#[test]
fn a_batch_of_disjoint_claims_grants_each() {
    let format = "sha1";
    let hash = |text: &str| blob_oid(format, text.as_bytes());
    let planned = plan(
        format,
        &state(format, &[]),
        &[single("j1", None, &["a.md"]), single("j2", None, &["b.md"])],
    );
    assert!(planned.granted());
    let (j1, j2) = (
        hash(&record("j1", None, 0, "a.md")),
        hash(&record("j2", None, 0, "b.md")),
    );
    assert_eq!(
        transitions(&planned),
        [
            (
                format!("paths/{}", hash("a.md")),
                transition(None, write(&j1))
            ),
            ("jobs/j1".to_owned(), transition(None, write(&j1))),
            (
                format!("paths/{}", hash("b.md")),
                transition(None, write(&j2))
            ),
            ("jobs/j2".to_owned(), transition(None, write(&j2))),
        ]
    );
}

#[test]
fn unicode_and_literal_glob_characters_are_path_bytes() {
    let format = "sha256";
    let hash = |text: &str| blob_oid(format, text.as_bytes());
    let held = Lock {
        job: "x",
        holder: "other",
        expires: 2_000_000,
        parent: None,
        note: None,
        paths: &["dócs/*.md"],
    };
    let state = state(format, &[held]);
    let free = plan(
        format,
        &state,
        &[single("j", None, &["[x]?", "dócs/a.md", "docs/"])],
    );
    assert!(free.granted(), "{:?}", free.decisions);
    assert_eq!(
        free.plan
            .transition(format!("paths/{}", hash("dócs/")).as_bytes()),
        Some(&transition(None, After::Verify))
    );
    let refused = plan(format, &state, &[single("j", None, &["dócs/"])]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(vec![Refusal::Held {
            path: "dócs/".into(),
            holder: "other".into(),
            note: None,
            job: "x".into(),
            via: Some("dócs/*.md".into()),
            expires: 2_000_000,
        }])]
    );
}

#[test]
fn a_batch_naming_one_job_twice_is_a_plan_conflict() {
    let format = "sha1";
    let error = plan_batch(
        &state(format, &[]),
        &[single("j", None, &["a.md"]), single("j", None, &["b.md"])],
        NOW,
        |bytes| blob_oid(format, bytes),
    )
    .unwrap_err();
    assert_eq!(
        error,
        PlanError::Conflict(PlanConflict::TwoTransitions(b"jobs/j".to_vec()))
    );
}

#[test]
fn an_invalid_new_record_is_an_error_not_a_refusal() {
    let format = "sha1";
    let mut bad = single("j", None, &["a.md"]);
    bad.holder = "two\nlines".into();
    let error = plan_claim(&state(format, &[]), &bad, NOW, |bytes| {
        blob_oid(format, bytes)
    })
    .unwrap_err();
    assert!(
        matches!(error, PlanError::Record { ref job, .. } if job == "j"),
        "{error:?}"
    );
}

// ---------------------------------------------------------------- property

/// A random root that passes the mutation mode, built from a small vocabulary
/// so that families, prefixes and expiries collide often.
fn random_state(random: &mut Bytes, format: &str) -> Option<State> {
    const JOBS: [&str; 4] = ["a", "b", "c", "A"];
    const PATHS: [&str; 6] = ["src/", "src/x.md", "src/x/", "docs/a.md", "a", "a/"];
    const DIRS: [&str; 4] = ["src/", "src/x/", "docs/", "a/"];
    const EXPIRES: [u64; 4] = [NOW - 1, NOW, NOW + 1, 2_000_000];
    let hash = |text: &str| blob_oid(format, text.as_bytes());
    let mut used: Vec<&str> = Vec::new();
    let mut rows: Vec<(String, String)> = Vec::new();
    for job in JOBS {
        if random.below(3) == 0 {
            continue;
        }
        let mut paths: Vec<&str> = (0..=random.below(2))
            .map(|_| PATHS[random.below(PATHS.len())])
            .filter(|path| !used.contains(path))
            .collect();
        paths.sort_unstable();
        paths.dedup();
        if paths.is_empty() {
            continue;
        }
        used.extend(&paths);
        let parent = (random.below(3) == 0).then(|| JOBS[random.below(JOBS.len())]);
        let text = format!(
            "schema: git-locks/1\njob: {job}\nholder: {}\nclaimed: 1\nexpires: {}\n{}acquisition: a\npaths:\n{}\n",
            ["h", "H"][random.below(2)],
            EXPIRES[random.below(EXPIRES.len())],
            parent.map_or_else(String::new, |parent| format!("parent: {parent}\n")),
            paths.join("\n")
        );
        rows.push((format!("jobs/{job}"), text.clone()));
        for path in paths {
            rows.push((format!("paths/{}", hash(path)), text.clone()));
        }
    }
    for directory in DIRS {
        if random.below(2) == 0 {
            rows.push((
                format!("dirs/{}", hash(directory)),
                format!("old directory token for {directory}"),
            ));
        }
    }
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_bytes()))
        .collect();
    let state = decode(&snapshot(format, &rows)).expect("decode");
    validate_relations(&state, NOW, hash).ok().map(|()| state)
}

fn random_requests(random: &mut Bytes) -> Vec<ClaimRequest> {
    const JOBS: [&str; 5] = ["a", "b", "c", "A", "n"];
    const PATHS: [&str; 8] = [
        "src/",
        "src/x.md",
        "src/x/",
        "src/x/y.md",
        "docs/a.md",
        "a",
        "a/",
        "b.md",
    ];
    let mut jobs: Vec<&str> = Vec::new();
    (0..=random.below(3))
        .filter_map(|_| {
            let job = JOBS[random.below(JOBS.len())];
            // One job twice in a batch is a plan conflict, not a decision.
            (!jobs.contains(&job)).then(|| {
                jobs.push(job);
                ClaimRequest {
                    job: job.to_owned(),
                    holder: ["h", "H"][random.below(2)].to_owned(),
                    expires: NOW + 1 + u64::try_from(random.below(1000)).expect("small"),
                    parent: (random.below(3) == 0)
                        .then(|| JOBS[random.below(JOBS.len())].to_owned()),
                    note: (random.below(4) == 0).then(|| "n".to_owned()),
                    acquisition: format!("q-{job}"),
                    paths: (0..=random.below(2))
                        .map(|_| PATHS[random.below(PATHS.len())].to_owned())
                        .collect(),
                }
            })
        })
        .collect()
}

/// Apply `planned` to `state`: every expectation must hold, and every write
/// must name a blob of the state or the plan. Returns the successor's rows.
fn apply(state: &State, planned: &Planned) -> Vec<(String, Vec<u8>)> {
    let mut entries: BTreeMap<Vec<u8>, (String, Vec<u8>)> = state
        .entries
        .iter()
        .map(|entry| {
            let raw = entry.record.raw();
            (
                entry.name.clone(),
                (raw.oid().to_owned(), raw.bytes().to_vec()),
            )
        })
        .collect();
    for (entry, transition) in planned.plan.transitions() {
        assert_eq!(
            entries.get(entry).map(|(oid, _)| oid.as_str()),
            transition.before.as_deref(),
            "the expectation for {}",
            String::from_utf8_lossy(entry)
        );
        match &transition.after {
            After::Verify => {}
            After::Delete => {
                entries.remove(entry);
            }
            After::Write(oid) => {
                let bytes = planned
                    .blobs
                    .get(oid)
                    .expect("a planned write names a planned blob");
                entries.insert(entry.to_vec(), (oid.clone(), bytes.clone()));
            }
        }
    }
    entries
        .into_iter()
        .map(|(name, (_, bytes))| (String::from_utf8(name).expect("UTF-8 entry"), bytes))
        .collect()
}

/// Every plan, applied to its random root, leaves a root the mutation mode
/// accepts; a refused batch plans nothing.
#[test]
fn every_granted_plan_preserves_the_invariants_of_its_random_root() {
    let mut random = Bytes(0x9E37_79B9_7F4A_7C15);
    let (mut granted, mut refused, mut conflicts, mut roots) = (0, 0, 0, 0);
    let mut directory_moves = [0; FORMATS.len()];
    for round in 0..4_000 {
        let format_index = round % FORMATS.len();
        let format = FORMATS[format_index];
        let Some(state) = random_state(&mut random, format) else {
            continue;
        };
        roots += 1;
        let requests = random_requests(&mut random);
        let planned = match plan_batch(&state, &requests, NOW, |bytes| blob_oid(format, bytes)) {
            Ok(planned) => planned,
            // As `plan_set` makes Bash fail, a batch whose claims plan
            // contradictory transitions for one entry fails whole, such as
            // one claim evicting a job that a later claim of the batch renews.
            Err(PlanError::Conflict(_)) => {
                conflicts += 1;
                continue;
            }
            Err(error) => panic!("round {round}: {error}"),
        };
        assert_eq!(planned.decisions.len(), requests.len(), "round {round}");
        if !planned.granted() {
            refused += 1;
            assert_eq!(planned.plan.transitions().count(), 0, "round {round}");
            continue;
        }
        granted += 1;
        let rows = apply(&state, &planned);
        directory_moves[format_index] += planned
            .plan
            .transitions()
            .filter(|(entry, transition)| {
                entry.starts_with(b"dirs/")
                    && matches!(
                        (&transition.before, &transition.after),
                        (Some(before), After::Write(after)) if before != after
                    )
            })
            .count();
        let rows: Vec<(&str, &[u8])> = rows
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        let successor = decode(&snapshot(format, &rows))
            .unwrap_or_else(|error| panic!("round {round}: {error}"));
        let hash = |path: &str| blob_oid(format, path.as_bytes());
        assert_eq!(
            validate_relations(&successor, NOW, hash),
            Ok(()),
            "round {round}: {requests:?} on {state:?}"
        );
    }
    assert!(
        roots > 1_000 && granted > 300 && refused > 300 && conflicts < roots / 10,
        "the generator must reach both verdicts: {roots} roots, {granted} granted, {refused} refused, {conflicts} conflicts"
    );
    assert!(
        directory_moves.iter().all(|moves| *moves > 0),
        "the generator must move an existing directory entry in both formats: {directory_moves:?}"
    );
}

// ---------------------------------------------------------------- purity

/// The source before and after occurrences of a whole identifier.
fn identifier_contexts<'a>(
    code: &'a str,
    name: &'a str,
) -> impl Iterator<Item = (&'a str, &'a str)> {
    code.match_indices(name).filter_map(move |(start, _)| {
        let before = &code[..start];
        let after = &code[start + name.len()..];
        (!is_ident(before.chars().next_back().as_ref()) && !is_ident(after.chars().next().as_ref()))
            .then_some((before, after))
    })
}

/// The leaf paths of one use tree: `a::{b, c::{d, e}}` is `a::b`, `a::c::d`
/// and `a::c::e`.
fn use_leaves(tree: &str) -> Vec<String> {
    let tree = tree.trim();
    let Some(open) = tree.find('{') else {
        let path = tree
            .split_whitespace()
            .take_while(|word| *word != "as")
            .collect();
        return vec![path];
    };
    let prefix = &tree[..open];
    let inner = tree[open + 1..].strip_suffix('}').expect("a closed group");
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (at, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&inner[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    parts
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .flat_map(|part| use_leaves(&format!("{prefix}{part}")))
        .collect()
}

#[test]
fn use_trees_flatten_to_their_leaf_paths() {
    assert_eq!(use_leaves("std::fmt"), ["std::fmt"]);
    assert_eq!(
        use_leaves("crate::{git::{Runner, Bounded}, Plan,\n    decode::lock_record}"),
        [
            "crate::git::Runner",
            "crate::git::Bounded",
            "crate::Plan",
            "crate::decode::lock_record"
        ]
    );
}

/// The names `src/lib.rs` re-exports from the pure modules the planner may
/// use: decoding, the plan and the predicates.
fn pure_items() -> Vec<String> {
    let lib = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs"))
        .expect("read lib.rs");
    let lib = code_only(&lib);
    let mut items = Vec::new();
    for statement in lib.split(';') {
        let Some(tree) = statement.trim().strip_prefix("pub use ") else {
            continue;
        };
        for leaf in use_leaves(tree) {
            for module in ["decode::", "plan::", "predicates::"] {
                if let Some(item) = leaf.strip_prefix(module) {
                    items.push(format!("crate::{item}"));
                }
            }
        }
    }
    assert!(
        items.len() > 20,
        "lib.rs re-exports the pure modules: {items:?}"
    );
    items
}

/// Rust cannot stop one module of a crate from naming another's public items,
/// so each planner's dependencies are checked against an allow-list: every
/// `use` names an item of the decode, plan or predicates modules,
/// `std::collections` or `std::fmt`; every other path outside a `use` is one
/// of two standard library items; and nothing names `super`, `self::` or an
/// external crate. Nothing that runs Git, touches files or ends the process
/// can be named.
#[test]
fn the_planner_module_names_only_pure_items() {
    assert_names_only_pure_items("claim.rs");
}

/// The semaphore planners (git-stunts/locks#132) meet the same allow-list.
#[test]
fn the_semaphore_planner_module_names_only_pure_items() {
    assert_names_only_pure_items("semaphore.rs");
}

/// The renewal, release and sweep planners (git-stunts/locks#133) meet the
/// same allow-list, and may also name the claim planner's record and family
/// helpers, because `claim.rs` meets it too.
#[test]
fn the_lifecycle_planner_module_names_only_pure_items() {
    assert_names_only_pure_items_or("lifecycle.rs", &["crate::claim::", "crate::semaphore::"]);
}

/// The admission planners (git-stunts/locks#14) meet the same allow-list,
/// and may also name the claim, semaphore and lifecycle planners, because
/// those meet it too.
#[test]
fn the_admission_planner_module_names_only_pure_items() {
    assert_names_only_pure_items_or(
        "admission.rs",
        &["crate::claim::", "crate::semaphore::", "crate::lifecycle::"],
    );
}

#[test]
fn the_isolation_guard_rejects_ways_to_hide_impure_code() {
    let planner = include_str!("../src/claim.rs");
    let cases = [
        ("child module", "mod helper;", "child module"),
        ("inline child module", "mod helper {}", "child module"),
        (
            "path-qualified child module",
            "#[path = \"helper.rs\"]\nmod helper;",
            "child module",
        ),
        ("include macro", "include ! (\"helper.rs\");", "include!"),
        (
            "line comment inside a string",
            r#"fn helper() { let _ = "//"; std::process::id(); }"#,
            "std::process::id",
        ),
        (
            "line comment inside a raw string",
            r##"fn helper() { let _ = r#"//"#; std::process::id(); }"##,
            "std::process::id",
        ),
        (
            "aliased impure import",
            "use std::{fmt, process::id as process_id};",
            "uses std::process::id, outside the pure modules",
        ),
        (
            "newline after use",
            "use\n    std :: process :: id as process_id;",
            "uses std::process::id, outside the pure modules",
        ),
        (
            "tab after use",
            "    use\tstd :: {fmt, process :: id as process_id};",
            "uses std::process::id, outside the pure modules",
        ),
        (
            "use followed immediately by a group",
            "use{std :: process :: id as process_id};",
            "uses std::process::id, outside the pure modules",
        ),
    ];
    let failures: Vec<_> = cases
        .into_iter()
        .filter_map(|(name, snippet, expected)| {
            let source = format!("{planner}\n{snippet}\n");
            let actual = pure_item_violation("claim.rs", &source, &[]);
            (!actual
                .as_deref()
                .is_some_and(|line| line.contains(expected)))
            .then_some((name, expected, actual))
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn the_isolation_guard_accepts_pure_imports_comments_and_literals() {
    let planner = include_str!("../src/claim.rs");
    let extra = r##"
use
    crate :: {Plan as ClaimPlan};
// mod helper;
/* include!("helper.rs"); */
const EXAMPLE: &str = r#"// mod helper; include!("helper.rs");"#;
fn raw_identifier() { let r#use = EXAMPLE; assert!(!r#use.is_empty()); }
"##;
    let source = format!("{planner}\n{extra}\nuse\tstd :: fmt as formatting;\n");
    assert_eq!(pure_item_violation("claim.rs", &source, &[]), None);
}

fn assert_names_only_pure_items(module: &str) {
    assert_names_only_pure_items_or(module, &[]);
}

/// As [`assert_names_only_pure_items`], also allowing `use` of the items under
/// each of `checked`, modules that meet the allow-list themselves.
fn assert_names_only_pure_items_or(module: &str, checked: &[&str]) {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join(module),
    )
    .unwrap_or_else(|error| panic!("read {module}: {error}"));
    if let Some(violation) = pure_item_violation(module, &source, checked) {
        panic!("{violation}");
    }
    assert!(source.contains("clippy::exit,") && source.contains("clippy::print_stderr,"));
}

fn pure_item_violation(module: &str, source: &str, checked: &[&str]) -> Option<String> {
    let code = code_only(source);
    if identifier_contexts(&code, "mod").any(|(before, _)| !before.ends_with("r#")) {
        return Some(format!("{module} declares a child module"));
    }
    if identifier_contexts(&code, "include").any(|(_, after)| after.trim_start().starts_with('!')) {
        return Some(format!("{module} expands include!"));
    }
    let allowed = pure_items();
    let mut body = String::new();
    let mut uses = 0;
    for statement in code.split_inclusive(';') {
        // Attributes and items without semicolons may precede an import.
        // Find the keyword independently of indentation or spacing in its tree.
        let Some((before, tree)) = identifier_contexts(statement, "use")
            .find(|(before, _)| !before.ends_with("r#") && !before.ends_with('\''))
        else {
            body.push_str(statement);
            continue;
        };
        body.push_str(before);
        uses += 1;
        for leaf in use_leaves(tree.trim_end_matches(';')) {
            let pure = allowed.contains(&leaf)
                || ["crate::decode::", "crate::plan::", "crate::predicates::"]
                    .iter()
                    .chain(checked)
                    .any(|module| leaf.starts_with(module))
                || leaf.starts_with("std::collections::")
                || leaf == "std::fmt";
            if !pure {
                return Some(format!("{module} uses {leaf}, outside the pure modules"));
            }
        }
    }
    assert!(uses >= 3, "the use statements were found: {uses}");
    for forbidden in [
        "extern crate",
        "super::",
        "self::",
        "crate::",
        "::std",
        "core::",
        "alloc::",
    ] {
        if body.contains(forbidden) {
            return Some(format!("{module} names {forbidden} outside a use"));
        }
    }
    let mut rest = body.as_str();
    while let Some(at) = rest.find("std::") {
        let path: String = rest[at..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        if !["std::slice::from_ref", "std::error::Error"].contains(&path.as_str()) {
            return Some(format!("{module} names {path}"));
        }
        rest = &rest[at + path.len()..];
    }
    None
}
