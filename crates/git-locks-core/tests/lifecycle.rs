//! The renewal, release and sweep planners on states built in memory, in both
//! hash formats. `tests/support/lifecycles.rs` pairs each fixture with the
//! Bash line of `lib/140-extend.sh`, `lib/110-release.sh` or
//! `lib/150-sweep.sh`, which `tests/read_state.rs` checks against the Bash
//! reference. The expected plans below are written out by hand, independent of
//! the planners.
//!
//! The Bash cases these mirror, by test:
//!
//! | Bash case | Planner test |
//! | --- | --- |
//! | `test/renewal.py` `expired unguarded`, `expired guarded` | table cases "renew a lease whose expiry equals now", "renew an expired lease with a matching guard" |
//! | `test/renewal.py` `live acquisition guard` | table cases "renew with a stale acquisition guard", "renew with a matching acquisition guard"; `a_renewal_keeps_the_acquisition_and_rewrites_every_entry_of_the_record` |
//! | `test/renewal.py` `retry rechecks expired`, `retry rechecks superseded` | the replan loop of git-stunts/locks#147; each replan is a fresh `plan_extend`, so the two table refusals above are the per-pass decisions |
//! | `test/renewal.py` `invalid guard` | none: a usage error of the command parser (git-stunts/locks#68), before planning |
//! | `docs/time.md` (Renewal): `now + ttl` may shorten | table case "renewal shortens a lease"; `a_renewal_sets_now_plus_ttl_even_when_that_shortens_the_lease` |
//! | `test/release-guards.py` `matching`, `omitted` | table cases "release with a matching acquisition guard", "release with no guard" |
//! | `test/release-guards.py` stale values (`stale-acquisition`, `*`, `[0-9]*`, `?*`) | stale guard table cases and `lifecycle_guards_compare_stored_acquisitions_byte_for_byte` |
//! | `test/acquisition-identity.py` stored path identities | `lifecycle_guards_compare_stored_acquisitions_byte_for_byte` |
//! | `test/release-guards.py` `guard_pair` (`matching`, `stale-record`, `stale-acquisition`, `record-as-acquisition`, both orders) | the table cases "release with both guards matching", "... a stale record and a matching acquisition", "... a matching record and a stale acquisition" (each in both orders) and "release with the record ID as acquisition" |
//! | `test/release-guards.py` `absent_guard` | table cases "release an absent job", "release an absent job with a guard" |
//! | `test/release-guards.py` `multi-job` | table case "several jobs in one release" |
//! | `test/release-guards.py` invalid values (empty, CR, LF, invalid UTF-8) | none: usage errors of the command parser (git-stunts/locks#68) |

use std::collections::{BTreeMap, BTreeSet};

use git_locks_core::{
    After, ExtendDecision, ExtendPlanned, ExtendRequest, LifecycleError, LockRecord, Plan, Record,
    ReleaseDecision, ReleasePlanned, ReleaseRequest, RenewalRefusal, State, SweepListing, Swept,
    Transition, decode, is_live, lease_expiry, plan_extend, plan_release, plan_sweep,
    validate_relations,
};

mod support {
    pub mod lifecycles;
    pub mod locks;
    pub mod objects;
    pub mod random;
}
use support::lifecycles::{AcquisitionGuard, CASES, Command, NOW, RecordGuard, Released};
use support::locks::{Lock, rows};
use support::objects::{FORMATS, blob_oid, snapshot};
use support::random::Bytes;

const INTEGER_MAX: u64 = 9_223_372_036_854_775_807;

/// A decoded state holding `locks`.
fn state(format: &str, locks: &[Lock]) -> State {
    let rows = rows(locks, |path| blob_oid(format, path.as_bytes()));
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, record)| (name.as_str(), record.as_bytes()))
        .collect();
    decode(&snapshot(format, &rows)).unwrap_or_else(|error| panic!("{format}: {error}"))
}

fn hash(format: &str) -> impl Fn(&[u8]) -> String + '_ {
    move |bytes| blob_oid(format, bytes)
}

fn path_entry(format: &str, path: &str) -> String {
    format!("paths/{}", blob_oid(format, path.as_bytes()))
}

/// The object ID of entry `name` of `state`.
fn oid_of(state: &State, name: &str) -> Option<String> {
    state
        .entries
        .iter()
        .find(|entry| entry.name == name.as_bytes())
        .map(|entry| entry.record.raw().oid().to_owned())
}

/// The planned transitions, in first-statement order, with entry names as text.
fn transitions(plan: &Plan) -> Vec<(String, Transition)> {
    plan.transitions()
        .map(|(entry, transition)| {
            (
                String::from_utf8(entry.to_vec()).expect("UTF-8 entry"),
                transition.clone(),
            )
        })
        .collect()
}

fn transition(before: Option<String>, after: After) -> Transition {
    Transition { before, after }
}

fn acquisition_guard(state: &State, job: &str, guard: AcquisitionGuard) -> Option<String> {
    match guard {
        AcquisitionGuard::Absent => None,
        AcquisitionGuard::Value(value) => Some(value.to_owned()),
        AcquisitionGuard::Record => oid_of(state, &format!("jobs/{job}")),
    }
}

fn release_request(format: &str, state: &State, released: &Released) -> ReleaseRequest {
    let current = oid_of(state, &format!("jobs/{}", released.job));
    ReleaseRequest {
        job: released.job.to_owned(),
        record: match released.record {
            RecordGuard::Absent => None,
            RecordGuard::Current => current,
            RecordGuard::Stale => Some("0".repeat(blob_oid(format, b"").len())),
        },
        acquisition: acquisition_guard(state, released.job, released.acquisition),
    }
}

/// A JSON array of job IDs, which need no escapes.
fn jobs(cascaded: &[String]) -> String {
    let items: Vec<String> = cascaded.iter().map(|job| format!("\"{job}\"")).collect();
    format!("[{}]", items.join(","))
}

/// The exit status and Bash lines of an extend decision.
fn extend_lines(decision: &ExtendDecision) -> (i32, Vec<String>) {
    match decision {
        ExtendDecision::Extended { job, expires, .. } => (
            0,
            vec![format!(
                r#"{{"event":"extended","job":"{job}","expires":{expires}}}"#
            )],
        ),
        ExtendDecision::Missing { job } => {
            (1, vec![format!(r#"{{"event":"missing","job":"{job}"}}"#)])
        }
        ExtendDecision::Refused { job, reason } => (
            1,
            vec![format!(
                r#"{{"event":"refused","reason":"{}","job":"{job}"}}"#,
                reason.as_str()
            )],
        ),
    }
}

fn release_line(decision: &ReleaseDecision) -> String {
    match decision {
        ReleaseDecision::Released {
            job,
            paths,
            cascaded,
        } if cascaded.is_empty() => {
            format!(r#"{{"event":"released","job":"{job}","paths":{paths}}}"#)
        }
        ReleaseDecision::Released {
            job,
            paths,
            cascaded,
        } => format!(
            r#"{{"event":"released","job":"{job}","paths":{paths},"cascaded":{}}}"#,
            jobs(cascaded)
        ),
        ReleaseDecision::Nothing {
            job,
            superseded: true,
        } => format!(r#"{{"event":"nothing","job":"{job}","reason":"superseded"}}"#),
        ReleaseDecision::Nothing {
            job,
            superseded: false,
        } => format!(r#"{{"event":"nothing","job":"{job}"}}"#),
    }
}

fn swept_line(swept: &Swept) -> String {
    let cascaded = if swept.cascaded.is_empty() {
        String::new()
    } else {
        format!(",\"cascaded\":{}", jobs(&swept.cascaded))
    };
    format!(
        r#"{{"event":"swept","job":"{}","holder":"{}","expires":{}{cascaded}}}"#,
        swept.job, swept.holder, swept.expires
    )
}

/// The plan, blobs, exit status and Bash lines of one table command.
fn run(format: &str, state: &State, command: &Command) -> (Plan, usize, i32, Vec<String>) {
    match command {
        Command::Extend {
            job,
            ttl,
            acquisition,
        } => {
            let request = ExtendRequest {
                job: (*job).to_owned(),
                ttl: *ttl,
                acquisition: acquisition_guard(state, job, *acquisition),
            };
            let planned = plan_extend(state, &request, NOW, hash(format))
                .unwrap_or_else(|error| panic!("{format}: {error}"));
            let (exit, lines) = extend_lines(&planned.decision);
            (planned.plan, planned.blobs.len(), exit, lines)
        }
        Command::Release(released) => {
            let requests: Vec<ReleaseRequest> = released
                .iter()
                .map(|released| release_request(format, state, released))
                .collect();
            let planned = plan_release(state, &requests, hash(format))
                .unwrap_or_else(|error| panic!("{format}: {error}"));
            let lines = planned.decisions.iter().map(release_line).collect();
            (planned.plan, 0, 0, lines)
        }
        Command::Sweep => {
            let (plan, reports) = sweep_successors(format, state);
            let lines = reports.iter().map(swept_line).collect();
            (plan, 0, 0, lines)
        }
    }
}

// ---------------------------------------------------------------- table

/// Every fixture yields the table's exit status and Bash lines; a refusal or
/// a decision with nothing to change plans nothing.
#[test]
fn each_bash_line_has_a_fixture_with_the_matching_decision() {
    for format in FORMATS {
        for case in CASES {
            let label = format!("{format} {}", case.label);
            let state = state(format, case.locks);
            let (plan, blobs, exit, lines) = run(format, &state, &case.command);
            assert_eq!(
                (exit, lines.clone()),
                (
                    case.exit,
                    case.lines.iter().map(|line| (*line).to_owned()).collect()
                ),
                "{label}"
            );
            let changes = case.lines.iter().any(|line| {
                ["extended", "released", "swept"]
                    .iter()
                    .any(|event| line.contains(&format!("\"event\":\"{event}\"")))
            });
            assert_eq!(plan.transitions().count() > 0, changes, "{label}: {plan:?}");
            if !changes {
                assert_eq!(blobs, 0, "{label}");
            }
            assert_eq!(plan.observed_root(), state.root.as_deref(), "{label}");
        }
    }
}

/// Option order must not remove a guard: every release case that gives
/// `--acquisition` before `--record` has a twin with the other order, the
/// same guards and the same lines. A request has no option order, so both
/// twins are one request to the planner, and the table test above checks it
/// against both Bash orders.
#[test]
fn every_reversed_guard_order_has_a_twin_with_the_same_lines() {
    let guards = |released: &Released| format!("{:?} {:?}", released.record, released.acquisition);
    let mut reversed = 0;
    for case in CASES {
        let Command::Release([one]) = case.command else {
            continue;
        };
        if !one.reversed {
            continue;
        }
        reversed += 1;
        let twin = CASES.iter().find(|other| {
            matches!(other.command, Command::Release([two])
                if !two.reversed && two.job == one.job && guards(two) == guards(one))
                && other.locks.len() == case.locks.len()
        });
        let twin = twin.unwrap_or_else(|| panic!("{}: no twin", case.label));
        assert_eq!(twin.lines, case.lines, "{}", case.label);
    }
    assert_eq!(reversed, 3, "the three guard pairs of `guard_pair`");
}

// ---------------------------------------------------------------- extend

/// The record text `record_text` writes for `j`, holding `x.md` and `src/`.
fn renewed(expires: u64) -> String {
    format!(
        "schema: git-locks/1\njob: j\nholder: h\nclaimed: 1\nexpires: {expires}\nfamily: 0\nacquisition: a-j\npaths:\nx.md\nsrc/\n"
    )
}

fn extend(format: &str, state: &State, ttl: u64, acquisition: Option<&str>) -> ExtendPlanned {
    let request = ExtendRequest {
        job: "j".into(),
        ttl,
        acquisition: acquisition.map(str::to_owned),
    };
    plan_extend(state, &request, NOW, hash(format))
        .unwrap_or_else(|error| panic!("{format}: {error}"))
}

const TWO_PATHS: &[Lock] = &[Lock {
    job: "j",
    holder: "h",
    expires: 2_000_000,
    parent: None,
    note: None,
    paths: &["x.md", "src/"],
}];

#[test]
fn a_renewal_keeps_the_acquisition_and_rewrites_every_entry_of_the_record() {
    for format in FORMATS {
        let state = state(format, TWO_PATHS);
        let old = oid_of(&state, "jobs/j");
        let planned = extend(format, &state, 1_000, Some("a-j"));
        let text = renewed(1_001_000);
        let new = blob_oid(format, text.as_bytes());
        assert_eq!(
            planned.decision,
            ExtendDecision::Extended {
                job: "j".into(),
                expires: 1_001_000,
                record: new.clone(),
                acquisition: "a-j".into(),
            },
            "{format}"
        );
        let write = || After::Write(new.clone());
        assert_eq!(
            transitions(&planned.plan),
            [
                ("jobs/j".to_owned(), transition(old.clone(), write())),
                (path_entry(format, "x.md"), transition(old.clone(), write())),
                (path_entry(format, "src/"), transition(old.clone(), write())),
            ],
            "{format}"
        );
        assert_eq!(
            planned.blobs,
            BTreeMap::from([(new.clone(), text.into_bytes())]),
            "{format}"
        );
    }
}

#[test]
fn lifecycle_guards_compare_stored_acquisitions_byte_for_byte() {
    let cases: &[(&str, &[&str])] = &[
        ("1000000-10-20", &["[0-9]*", "?*"]),
        ("*", &["*-other"]),
        ("?*", &["?*-other"]),
        ("opaque-legacy-owner", &["opaque-legacy-owner-other"]),
        (
            "owner-e\u{301}-雪",
            &["owner-e\u{301}-雪-other", "owner-é-雪"],
        ),
    ];
    for format in FORMATS {
        for &(identity, mismatches) in cases {
            let label = format!("{format} {identity:?}");
            let raw = TWO_PATHS[0]
                .text()
                .replace("acquisition: a-j\n", &format!("acquisition: {identity}\n"));
            let bytes = raw.as_bytes();
            let paths = [path_entry(format, "x.md"), path_entry(format, "src/")];
            let before = decode(&snapshot(
                format,
                &[("jobs/j", bytes), (&paths[0], bytes), (&paths[1], bytes)],
            ))
            .expect("decode stored identity");

            for guard in mismatches {
                let refused = extend(format, &before, 1_000, Some(guard));
                assert_eq!(
                    refused.decision,
                    ExtendDecision::Refused {
                        job: "j".into(),
                        reason: RenewalRefusal::Superseded,
                    },
                    "{label}: {guard:?}"
                );
                assert_eq!(refused.plan.transitions().count(), 0, "{label}");
                assert!(refused.blobs.is_empty(), "{label}");
            }
            let renewed = extend(format, &before, 1_000, Some(identity));
            assert!(
                matches!(&renewed.decision, ExtendDecision::Extended { acquisition, .. }
                    if acquisition == identity),
                "{label}: {renewed:?}"
            );
            let after = successor(
                format,
                &apply(&before, &renewed.plan, &renewed.blobs),
                &label,
            );

            let release = |record, guard: &str| {
                plan_release(
                    &after,
                    &[ReleaseRequest {
                        job: "j".into(),
                        record,
                        acquisition: Some(guard.into()),
                    }],
                    hash(format),
                )
                .expect("plan guarded release")
            };
            let old_record = oid_of(&before, "jobs/j").expect("original record");
            for refused in std::iter::once(release(Some(old_record), identity))
                .chain(mismatches.iter().map(|guard| release(None, guard)))
            {
                assert_eq!(
                    refused.decisions,
                    [ReleaseDecision::Nothing {
                        job: "j".into(),
                        superseded: true,
                    }],
                    "{label}"
                );
                assert_eq!(refused.plan.transitions().count(), 0, "{label}");
            }
            let released = release(None, identity);
            assert_eq!(
                released.decisions,
                [ReleaseDecision::Released {
                    job: "j".into(),
                    paths: 2,
                    cascaded: Vec::new(),
                }],
                "{label}"
            );
            assert!(
                apply(&after, &released.plan, &BTreeMap::new()).is_empty(),
                "{label}"
            );
        }
    }
}

#[test]
fn a_renewal_sets_now_plus_ttl_even_when_that_shortens_the_lease() {
    let format = "sha1";
    let state = state(format, TWO_PATHS);
    let planned = extend(format, &state, 20, None);
    let text = renewed(1_000_020);
    assert!(
        matches!(&planned.decision, ExtendDecision::Extended { expires: 1_000_020, record, .. }
            if *record == blob_oid(format, text.as_bytes())),
        "{:?}",
        planned.decision
    );
}

#[test]
fn a_renewal_keeps_parent_family_and_note_and_leaves_children_alone() {
    let format = "sha1";
    let parent = "schema: git-locks/1\njob: p\nholder: h\nclaimed: 5\nexpires: 2000000\nfamily: 7\nacquisition: a-p\nnote: n\npaths:\np.md\n";
    let child = "schema: git-locks/1\njob: c\nholder: h\nclaimed: 6\nexpires: 2000000\nparent: p\nfamily: 0\nacquisition: a-c\npaths:\nc.md\n";
    let (c, p) = (path_entry(format, "c.md"), path_entry(format, "p.md"));
    let rows = [
        ("jobs/c", child.as_bytes()),
        ("jobs/p", parent.as_bytes()),
        (c.as_str(), child.as_bytes()),
        (p.as_str(), parent.as_bytes()),
    ];
    let state = decode(&snapshot(format, &rows)).expect("decode");
    validate_relations(&state, NOW, |path| blob_oid(format, path.as_bytes())).expect("valid");
    let request = ExtendRequest {
        job: "p".into(),
        ttl: 10,
        acquisition: None,
    };
    let planned = plan_extend(&state, &request, NOW, hash(format)).expect("plan");
    let text = "schema: git-locks/1\njob: p\nholder: h\nclaimed: 5\nexpires: 1000010\nfamily: 7\nacquisition: a-p\nnote: n\npaths:\np.md\n";
    let new = blob_oid(format, text.as_bytes());
    assert_eq!(
        planned.blobs,
        BTreeMap::from([(new.clone(), text.as_bytes().to_vec())])
    );
    let names: Vec<String> = transitions(&planned.plan)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["jobs/p".to_owned(), path_entry(format, "p.md")]);
}

#[test]
fn renewal_refusals_plan_nothing_and_check_the_guard_before_liveness() {
    let format = "sha256";
    for (expires, guard, refusal) in [
        (NOW, None, RenewalRefusal::Expired),
        (NOW - 1, Some("a-j"), RenewalRefusal::Expired),
        (NOW, Some("other"), RenewalRefusal::Superseded),
        (2_000_000, Some("other"), RenewalRefusal::Superseded),
        (2_000_000, Some("A-J"), RenewalRefusal::Superseded),
    ] {
        let state = state(
            format,
            &[Lock {
                job: "j",
                holder: "h",
                expires,
                parent: None,
                note: None,
                paths: &["x.md"],
            }],
        );
        let planned = extend(format, &state, 1_000, guard);
        assert_eq!(
            planned.decision,
            ExtendDecision::Refused {
                job: "j".into(),
                reason: refusal,
            },
            "{expires} {guard:?}"
        );
        assert_eq!(planned.plan, Plan::new(state.root.clone()));
        assert!(planned.blobs.is_empty());
    }
}

#[test]
fn the_renewal_expiry_is_bounded_by_the_integer_limit() {
    assert_eq!(lease_expiry(NOW, 1_000), Some(1_001_000));
    assert_eq!(lease_expiry(INTEGER_MAX - 6, 6), Some(INTEGER_MAX));
    assert_eq!(lease_expiry(INTEGER_MAX - 6, 7), None);
    assert_eq!(lease_expiry(INTEGER_MAX, 1), None);
    assert_eq!(lease_expiry(u64::MAX, 1), None);

    let format = "sha1";
    let state = state(format, TWO_PATHS);
    let request = ExtendRequest {
        job: "j".into(),
        ttl: INTEGER_MAX - NOW + 1,
        acquisition: None,
    };
    assert_eq!(
        plan_extend(&state, &request, NOW, hash(format)),
        Err(LifecycleError::Expiry {
            job: "j".into(),
            now: NOW,
            ttl: INTEGER_MAX - NOW + 1,
        })
    );
    let at_limit = extend(format, &state, INTEGER_MAX - NOW, None);
    assert!(
        matches!(
            at_limit.decision,
            ExtendDecision::Extended {
                expires: INTEGER_MAX,
                ..
            }
        ),
        "{:?}",
        at_limit.decision
    );
}

// ---------------------------------------------------------------- release

#[test]
fn releasing_a_parent_deletes_it_then_each_descendant_in_byte_order() {
    for format in FORMATS {
        let locks = &[
            Lock {
                job: "p",
                holder: "h",
                expires: 2_000_000,
                parent: None,
                note: None,
                paths: &["p.md"],
            },
            Lock {
                job: "d",
                holder: "h",
                expires: 2_000_000,
                parent: Some("p"),
                note: None,
                paths: &["d.md"],
            },
            Lock {
                job: "c",
                holder: "h",
                expires: 2_000_000,
                parent: Some("d"),
                note: None,
                paths: &["c.md"],
            },
            Lock {
                job: "x",
                holder: "h",
                expires: 2_000_000,
                parent: None,
                note: None,
                paths: &["x.md"],
            },
        ];
        let state = state(format, locks);
        let request = ReleaseRequest {
            job: "p".into(),
            record: None,
            acquisition: None,
        };
        let planned: ReleasePlanned = plan_release(&state, &[request], hash(format)).expect("plan");
        let delete = |name: &str, job: &str| {
            (
                name.to_owned(),
                transition(oid_of(&state, &format!("jobs/{job}")), After::Delete),
            )
        };
        assert_eq!(
            transitions(&planned.plan),
            [
                delete("jobs/p", "p"),
                delete(&path_entry(format, "p.md"), "p"),
                delete("jobs/c", "c"),
                delete(&path_entry(format, "c.md"), "c"),
                delete("jobs/d", "d"),
                delete(&path_entry(format, "d.md"), "d"),
            ],
            "{format}"
        );
        assert_eq!(
            planned.decisions,
            [ReleaseDecision::Released {
                job: "p".into(),
                paths: 3,
                cascaded: vec!["c".into(), "d".into()],
            }]
        );
    }
}

// ---------------------------------------------------------------- sweep

/// Apply each listed sweep publication in sequence and collect the transitions
/// for tests that also verify the final state against the initial snapshot.
fn sweep_successors(format: &str, initial: &State) -> (Plan, Vec<Swept>) {
    let mut current = initial.clone();
    let mut listing = SweepListing::new(initial, NOW);
    let mut combined = Plan::new(initial.root.clone());
    let mut reports = Vec::new();
    while let Some(candidate) = listing.next_candidate() {
        let mut planned = plan_sweep(&current, &candidate, hash(format))
            .expect("plan a candidate")
            .expect("candidate must still exist after earlier sweep publications");
        for (entry, transition) in planned.plan.transitions() {
            combined
                .set(
                    entry,
                    transition.before.as_deref(),
                    transition.after.clone(),
                )
                .expect("combine disjoint sweep publications");
        }
        current = successor(
            format,
            &apply(&current, &planned.plan, &BTreeMap::new()),
            candidate.job(),
        );
        listing.record_publication(&mut planned.swept);
        reports.push(planned.swept);
    }
    (combined, reports)
}

#[test]
fn a_listed_sweep_keeps_its_original_candidates_and_record_guard() {
    for format in FORMATS {
        let initial = state(
            format,
            &[Lock {
                job: "listed",
                holder: "h",
                expires: NOW,
                parent: None,
                note: None,
                paths: &["listed.md"],
            }],
        );
        let mut listing = SweepListing::new(&initial, NOW);
        let listed = listing.next_candidate().expect("expired candidate");
        assert_eq!(listed.job(), "listed");
        let changed = state(
            format,
            &[
                Lock {
                    job: "listed",
                    holder: "h",
                    expires: NOW - 1,
                    parent: None,
                    note: None,
                    paths: &["replacement.md"],
                },
                Lock {
                    job: "added",
                    holder: "h",
                    expires: NOW,
                    parent: None,
                    note: None,
                    paths: &["added.md"],
                },
            ],
        );
        assert!(
            plan_sweep(&changed, &listed, hash(format))
                .expect("plan")
                .is_none()
        );
        assert!(listing.next_candidate().is_none(), "the listing was fixed");
    }
}

#[test]
fn a_sweep_deletes_every_expired_family_and_nothing_live() {
    for format in FORMATS {
        let locks = &[
            Lock {
                job: "a",
                holder: "h",
                expires: NOW,
                parent: None,
                note: None,
                paths: &["a.md"],
            },
            Lock {
                job: "b",
                holder: "h",
                expires: 2_000_000,
                parent: Some("a"),
                note: None,
                paths: &["b.md"],
            },
            Lock {
                job: "c",
                holder: "h",
                expires: NOW + 1,
                parent: None,
                note: None,
                paths: &["c.md"],
            },
        ];
        let state = state(format, locks);
        let (plan, reports) = sweep_successors(format, &state);
        let delete = |name: &str, job: &str| {
            (
                name.to_owned(),
                transition(oid_of(&state, &format!("jobs/{job}")), After::Delete),
            )
        };
        assert_eq!(
            transitions(&plan),
            [
                delete("jobs/a", "a"),
                delete(&path_entry(format, "a.md"), "a"),
                delete("jobs/b", "b"),
                delete(&path_entry(format, "b.md"), "b"),
            ],
            "{format}"
        );
        assert_eq!(
            reports,
            [Swept {
                job: "a".into(),
                holder: "h".into(),
                expires: NOW,
                cascaded: vec!["b".into()],
            }]
        );
    }
}

// ---------------------------------------------------------------- property

/// A random root that passes the mutation mode, built from a small vocabulary
/// so that families, expiries and guards collide often.
fn random_state(random: &mut Bytes, format: &str) -> Option<State> {
    const JOBS: [&str; 5] = ["a", "b", "c", "d", "A"];
    const PATHS: [&str; 7] = ["src/", "src/x.md", "docs/a.md", "a", "a/", "b.md", "c.md"];
    const EXPIRES: [u64; 4] = [NOW - 1, NOW, NOW + 1, 2_000_000];
    let hash = |text: &str| blob_oid(format, text.as_bytes());
    let mut used: Vec<&str> = Vec::new();
    let mut rows: Vec<(String, String)> = Vec::new();
    for job in JOBS {
        if random.below(4) == 0 {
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
        let parent = (random.below(2) == 0).then(|| JOBS[random.below(JOBS.len())]);
        let text = format!(
            "schema: git-locks/1\njob: {job}\nholder: h\nclaimed: 1\nexpires: {}\n{}family: {}\nacquisition: a-{job}\npaths:\n{}\n",
            EXPIRES[random.below(EXPIRES.len())],
            parent.map_or_else(String::new, |parent| format!("parent: {parent}\n")),
            random.below(3),
            paths.join("\n")
        );
        rows.push((format!("jobs/{job}"), text.clone()));
        for path in paths {
            rows.push((format!("paths/{}", hash(path)), text.clone()));
        }
    }
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_bytes()))
        .collect();
    let state = decode(&snapshot(format, &rows)).expect("decode");
    validate_relations(&state, NOW, hash).ok().map(|()| state)
}

/// Apply `plan` to `state`: every expectation must hold, and every write must
/// name a blob of the plan. Returns the successor's rows.
fn apply(
    state: &State,
    plan: &Plan,
    blobs: &BTreeMap<String, Vec<u8>>,
) -> BTreeMap<String, Vec<u8>> {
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
    for (entry, transition) in plan.transitions() {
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
                let bytes = blobs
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

/// Decode `rows` and check them with the mutation mode at `NOW`.
fn successor(format: &str, rows: &BTreeMap<String, Vec<u8>>, label: &str) -> State {
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let state = decode(&snapshot(format, &rows)).unwrap_or_else(|error| panic!("{label}: {error}"));
    assert_eq!(
        validate_relations(&state, NOW, |path| blob_oid(format, path.as_bytes())),
        Ok(()),
        "{label}"
    );
    state
}

fn job_records(state: &State) -> impl Iterator<Item = &LockRecord> {
    state
        .entries
        .iter()
        .filter_map(|entry| match &entry.record {
            Record::Lock(lock) if entry.name.starts_with(b"jobs/") => Some(lock),
            _ => None,
        })
}

fn jobs_of(state: &State) -> Vec<(String, u64)> {
    job_records(state)
        .map(|lock| (lock.job().to_owned(), lock.expires()))
        .collect()
}

/// Reconstruct family membership from the original parent links, independently
/// of the planner's cascaded lists. An unrelated live job keeps its record.
fn assert_live_jobs_outside_families_remain(
    before: &State,
    after: &State,
    removed_roots: &BTreeSet<&str>,
    label: &str,
) {
    let locks: BTreeMap<_, _> = job_records(before).map(|lock| (lock.job(), lock)).collect();
    for lock in locks.values().filter(|lock| is_live(lock.expires(), NOW)) {
        let mut family = std::iter::successors(Some(lock.job()), |job| {
            locks.get(job).and_then(|record| record.parent())
        });
        if !family.any(|job| removed_roots.contains(job)) {
            assert_eq!(
                oid_of(after, &format!("jobs/{}", lock.job())).as_deref(),
                Some(lock.raw().oid()),
                "{label}: unrelated live job {} changed",
                lock.job()
            );
        }
    }
}

fn assert_release_successor(
    before: &State,
    after: &State,
    requests: &[ReleaseRequest],
    decisions: &[ReleaseDecision],
    label: &str,
) -> usize {
    // Eligibility comes from the original records and guards, even when an
    // earlier request in the same batch has already cascaded over a child.
    let requested_roots: BTreeSet<_> = job_records(before)
        .filter(|lock| {
            requests.iter().any(|request| {
                request.job == lock.job()
                    && request
                        .record
                        .as_deref()
                        .is_none_or(|id| id == lock.raw().oid())
                    && request
                        .acquisition
                        .as_deref()
                        .is_none_or(|id| id == lock.acquisition().as_str())
            })
        })
        .map(LockRecord::job)
        .collect();
    let remaining: Vec<String> = jobs_of(after).into_iter().map(|(job, _)| job).collect();
    let mut released_roots = BTreeSet::new();
    for decision in decisions {
        if let ReleaseDecision::Released { job, cascaded, .. } = decision {
            released_roots.insert(job.as_str());
            assert!(!remaining.contains(job), "{label}: {job} remains");
            for descendant in cascaded {
                assert!(!remaining.contains(descendant), "{label}: {descendant}");
            }
        }
    }
    assert_eq!(
        released_roots, requested_roots,
        "{label}: released roots must match original guarded requests"
    );
    assert_live_jobs_outside_families_remain(before, after, &requested_roots, label);
    released_roots.len()
}

/// Every plan of every planner, applied to its random root, leaves a root the
/// mutation mode accepts. A renewal keeps the job's acquisition; a release
/// removes the released jobs and their descendants; a sweep leaves no expired
/// job. Release and sweep preserve live jobs outside the affected families.
#[test]
fn every_plan_preserves_the_invariants_of_its_random_root() {
    const JOBS: [&str; 6] = ["a", "b", "c", "d", "A", "n"];
    let mut random = Bytes(0x0DDB_1A5E_5BAD_5EED);
    let (mut roots, mut extended, mut released, mut swept) = (0, 0, 0, 0);
    for round in 0..4_000 {
        let format = FORMATS[round % 2];
        let Some(state) = random_state(&mut random, format) else {
            continue;
        };
        roots += 1;
        let label = format!("round {round} on {state:?}");

        let job = JOBS[random.below(JOBS.len())];
        let guard =
            [None, Some(format!("a-{job}")), Some("a-x".to_owned())][random.below(3)].clone();
        let request = ExtendRequest {
            job: job.to_owned(),
            ttl: [1, 20, 1_000, 2_000_000][random.below(4)],
            acquisition: guard,
        };
        let planned = plan_extend(&state, &request, NOW, hash(format))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let after = successor(
            format,
            &apply(&state, &planned.plan, &planned.blobs),
            &label,
        );
        if let ExtendDecision::Extended {
            expires,
            acquisition,
            ..
        } = &planned.decision
        {
            extended += 1;
            assert_eq!(*expires, NOW + request.ttl, "{label}");
            assert_eq!(*acquisition, format!("a-{job}"), "{label}");
            assert!(
                jobs_of(&after).contains(&(job.to_owned(), *expires)),
                "{label}"
            );
        } else {
            assert_eq!(planned.plan.transitions().count(), 0, "{label}");
        }

        let requests: Vec<ReleaseRequest> = (0..=random.below(3))
            .map(|_| {
                let job = JOBS[random.below(JOBS.len())];
                ReleaseRequest {
                    job: job.to_owned(),
                    record: [
                        None,
                        oid_of(&state, &format!("jobs/{job}")),
                        Some("0".into()),
                    ][random.below(3)]
                    .clone(),
                    acquisition: [None, Some(format!("a-{job}")), Some("a-x".to_owned())]
                        [random.below(3)]
                    .clone(),
                }
            })
            .collect();
        let planned = plan_release(&state, &requests, hash(format))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let after = successor(
            format,
            &apply(&state, &planned.plan, &BTreeMap::new()),
            &label,
        );
        released += assert_release_successor(&state, &after, &requests, &planned.decisions, &label);

        let (plan, reports) = sweep_successors(format, &state);
        let after = successor(format, &apply(&state, &plan, &BTreeMap::new()), &label);
        swept += reports.len();
        for (job, expires) in jobs_of(&after) {
            assert!(expires > NOW, "{label}: {job} expired and remains");
        }
        let before = jobs_of(&state);
        let expired_roots: BTreeSet<_> = before
            .iter()
            .filter(|(_, expires)| !is_live(*expires, NOW))
            .map(|(job, _)| job.as_str())
            .collect();
        assert_live_jobs_outside_families_remain(&state, &after, &expired_roots, &label);
        if expired_roots.is_empty() {
            assert_eq!(plan.transitions().count(), 0, "{label}");
            assert!(reports.is_empty(), "{label}");
        }
    }
    assert!(
        roots > 1_000 && extended > 150 && released > 300 && swept > 300,
        "the generator must reach every outcome: {roots} roots, {extended} extended, {released} released, {swept} swept"
    );
}
