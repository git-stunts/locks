//! The semaphore planners on states built in memory, in both hash formats.
//! `tests/support/semaphores.rs` pairs each fixture with the Bash line of
//! `lib/170-semaphores.sh`, which `tests/read_state.rs` checks against the
//! Bash reference. The expected plans below are written out by hand,
//! independent of the planner.

use std::cell::Cell;
use std::collections::BTreeMap;

use git_locks_core::{
    After, Plan, SemAcquire, SemClaim, SemCreate, SemDecision, SemPlanError, SemPlanned,
    SemRefusal, SemRelease, SemView, SlotGrant, State, Transition, decode, plan_sem_acquire,
    plan_sem_create, plan_sem_delete, plan_sem_release, validate_relations, view_sem,
};

mod support {
    pub mod objects;
    pub mod random;
    pub mod semaphores;
}
use support::objects::{FORMATS, blob_oid, snapshot};
use support::random::Bytes;
use support::semaphores::{CASES, Command, NOW, RecordGuard, Sem, Slot, TTL, masked, rows};

/// A decoded state holding `rows`.
fn state_of(format: &str, rows: &[(String, String)]) -> State {
    let rows: Vec<(&str, &[u8])> = rows
        .iter()
        .map(|(name, record)| (name.as_str(), record.as_bytes()))
        .collect();
    decode(&snapshot(format, &rows)).unwrap_or_else(|error| panic!("{format}: {error}"))
}

fn state(format: &str, sems: &[Sem]) -> State {
    state_of(format, &rows(sems))
}

fn hash(format: &str) -> impl Fn(&[u8]) -> String + '_ {
    move |bytes| blob_oid(format, bytes)
}

/// The generation blob a plan made with token `g` writes.
fn generation(format: &str) -> String {
    blob_oid(format, b"generation g\n")
}

/// The object ID of entry `name` of `state`.
fn oid_of(state: &State, name: &str) -> Option<String> {
    state
        .entries
        .iter()
        .find(|entry| entry.name == name.as_bytes())
        .map(|entry| entry.record.raw().oid().to_owned())
}

fn acquire(job: &str, semaphores: &[(&str, Option<u64>)]) -> SemAcquire {
    SemAcquire {
        job: job.to_owned(),
        holder: "h".to_owned(),
        expires: NOW + TTL,
        acquisition: format!("q-{job}"),
        semaphores: semaphores
            .iter()
            .map(|(semaphore, count)| SemClaim {
                semaphore: (*semaphore).to_owned(),
                count: *count,
            })
            .collect(),
        generation: "g".to_owned(),
    }
}

/// A JSON string of fixture text, which needs no escapes.
fn json(text: &str) -> String {
    assert!(
        !text.contains(['"', '\\']) && !text.chars().any(char::is_control),
        "fixture text needs no JSON escapes: {text:?}"
    );
    format!("\"{text}\"")
}

fn count_field(count: u64) -> String {
    if count == 1 {
        String::new()
    } else {
        format!(",\"count\":{count}")
    }
}

/// The Bash `acquired` line (`SEM_ACQUIRED_LINE`) a grant stands for.
fn acquired_line(grant: &SlotGrant) -> String {
    format!(
        r#"{{"event":"acquired","semaphore":{},"job":{},"holder":{},"claimed":{},"expires":{},"live":{},"capacity":{},"record":{},"acquisition":{}{}}}"#,
        json(&grant.semaphore),
        json(&grant.job),
        json(&grant.holder),
        grant.claimed,
        grant.expires,
        grant.live,
        grant.capacity,
        json(&grant.record),
        json(&grant.acquisition),
        count_field(grant.count)
    )
}

/// The Bash lines a decision stands for.
fn lines(decision: &SemDecision) -> Vec<String> {
    match decision {
        SemDecision::Created {
            semaphore,
            capacity,
        } => vec![format!(
            r#"{{"event":"created","semaphore":{},"capacity":{capacity}}}"#,
            json(semaphore)
        )],
        SemDecision::Acquired(grants) => grants.iter().map(acquired_line).collect(),
        SemDecision::Released {
            semaphore,
            job,
            live,
            capacity,
        } => vec![format!(
            r#"{{"event":"released","semaphore":{},"job":{},"live":{live},"capacity":{capacity}}}"#,
            json(semaphore),
            json(job)
        )],
        SemDecision::Nothing {
            semaphore,
            job,
            superseded,
        } => vec![format!(
            r#"{{"event":"nothing","semaphore":{},"job":{}{}}}"#,
            json(semaphore),
            json(job),
            if *superseded {
                r#","reason":"superseded""#
            } else {
                ""
            }
        )],
        SemDecision::Deleted { semaphore } => vec![format!(
            r#"{{"event":"deleted","semaphore":{}}}"#,
            json(semaphore)
        )],
        SemDecision::Refused(refusal) => vec![refusal_line(refusal)],
    }
}

/// The Bash `sem_refusal` or `sem_missing` line a refusal stands for.
fn refusal_line(refusal: &SemRefusal) -> String {
    match refusal {
        SemRefusal::Missing { semaphore } => {
            format!(r#"{{"event":"missing","semaphore":{}}}"#, json(semaphore))
        }
        SemRefusal::Exists { semaphore } => format!(
            r#"{{"event":"refused","reason":"exists","semaphore":{}}}"#,
            json(semaphore)
        ),
        SemRefusal::Capacity {
            semaphore,
            capacity,
            live,
        } => format!(
            r#"{{"event":"refused","reason":"capacity","semaphore":{},"capacity":{capacity},"live":{live}}}"#,
            json(semaphore)
        ),
        SemRefusal::Live { semaphore, live } => format!(
            r#"{{"event":"refused","reason":"live","semaphore":{},"live":{live}}}"#,
            json(semaphore)
        ),
    }
}

/// The Bash `sem_show_line` a view stands for, at `NOW`.
fn show_line(view: &SemView) -> String {
    let slots: Vec<String> = view
        .slots
        .iter()
        .map(|slot| {
            format!(
                r#"{{"job":{},"holder":{},"claimed":{},"expires":{},"remaining":{},"record":{},"acquisition":{}{}}}"#,
                json(&slot.job),
                json(&slot.holder),
                slot.claimed,
                slot.expires,
                slot.expires - NOW,
                json(&slot.record),
                json(&slot.acquisition),
                count_field(slot.count)
            )
        })
        .collect();
    format!(
        r#"{{"semaphore":{},"capacity":{},"live":{},"slots":[{}]}}"#,
        json(&view.semaphore),
        view.capacity,
        view.live,
        slots.join(",")
    )
}

/// Run one table command through the Rust planners: its exit status as the
/// Bash command would report it, its lines, and the plan.
fn run(format: &str, state: &State, command: &Command) -> (i32, Vec<String>, Option<SemPlanned>) {
    let planned = match command {
        Command::Create { name, capacity } => plan_sem_create(
            state,
            &SemCreate {
                semaphore: (*name).to_owned(),
                capacity: *capacity,
                generation: "g".to_owned(),
            },
            NOW,
            hash(format),
        ),
        Command::Acquire { job, sems } => {
            plan_sem_acquire(state, &acquire(job, sems), NOW, hash(format))
        }
        Command::Release {
            name,
            job,
            record,
            acquisition,
        } => {
            let record = match record {
                RecordGuard::Absent => None,
                RecordGuard::Current => oid_of(state, &format!("sem/{name}/slots/{job}")),
                RecordGuard::Stale => Some("0".repeat(if format == "sha1" { 40 } else { 64 })),
            };
            plan_sem_release(
                state,
                &SemRelease {
                    semaphore: (*name).to_owned(),
                    job: (*job).to_owned(),
                    record,
                    acquisition: acquisition.map(str::to_owned),
                    generation: "g".to_owned(),
                },
                NOW,
                hash(format),
            )
        }
        Command::Delete { name } => plan_sem_delete(state, name, NOW),
        Command::Show { name } => {
            return match view_sem(state, name, NOW).expect("view") {
                Some(view) => (0, vec![show_line(&view)], None),
                None => (
                    1,
                    vec![refusal_line(&SemRefusal::Missing {
                        semaphore: (*name).to_owned(),
                    })],
                    None,
                ),
            };
        }
    }
    .unwrap_or_else(|error| panic!("{format}: {error}"));
    let exit = i32::from(matches!(planned.decision, SemDecision::Refused(_)));
    (exit, lines(&planned.decision), Some(planned))
}

/// The planned transitions with entry names as text.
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

fn write(oid: &str) -> After {
    After::Write(oid.to_owned())
}

// ---------------------------------------------------------------- the table

/// Every fixture yields the table's Bash lines and exit status; a refusal or
/// a `nothing` plans no transition and no blob.
#[test]
fn each_bash_semaphore_line_has_a_fixture_with_the_matching_decision() {
    for format in FORMATS {
        for case in CASES {
            let label = format!("{format} {}", case.label);
            let state = state(format, case.sems);
            let (exit, actual, planned) = run(format, &state, &case.command);
            // Pad the expected iterator so the vector comparison sees every extra line.
            let actual: Vec<String> = actual
                .iter()
                .zip(case.lines.iter().copied().chain(std::iter::repeat("")))
                .map(|(line, expected)| masked(line, expected))
                .collect();
            let expected: Vec<String> = case.lines.iter().map(ToString::to_string).collect();
            assert_eq!((exit, actual), (case.exit, expected), "{label}");
            if let Some(planned) = planned {
                assert_eq!(
                    planned.plan.observed_root(),
                    state.root.as_deref(),
                    "{label}"
                );
                if matches!(
                    planned.decision,
                    SemDecision::Refused(_) | SemDecision::Nothing { .. }
                ) {
                    assert_eq!(planned.plan.transitions().count(), 0, "{label}: no plan");
                    assert!(planned.blobs.is_empty(), "{label}: no blobs");
                }
            }
        }
    }
}

// ---------------------------------------------------------------- golden

#[test]
fn create_writes_canonical_metadata_and_a_generation() {
    for format in FORMATS {
        let state = state(format, &[]);
        let planned = plan_sem_create(
            &state,
            &SemCreate {
                semaphore: "s".to_owned(),
                capacity: 3,
                generation: "g".to_owned(),
            },
            NOW,
            hash(format),
        )
        .expect("plan");
        let meta = "schema: git-locks-sem/1\nsemaphore: s\ncapacity: 3\ncreated: 1000000\n";
        let meta_oid = blob_oid(format, meta.as_bytes());
        assert_eq!(
            transitions(&planned.plan),
            [
                ("sem/s/meta".to_owned(), transition(None, write(&meta_oid))),
                (
                    "sem/s/gen".to_owned(),
                    transition(None, write(&generation(format)))
                ),
            ]
        );
        assert_eq!(
            planned.blobs,
            BTreeMap::from([
                (meta_oid, meta.as_bytes().to_vec()),
                (generation(format), b"generation g\n".to_vec()),
            ])
        );
    }
}

#[test]
fn create_refuses_capacities_no_reader_accepts_as_errors() {
    let state = state("sha1", &[]);
    for capacity in [0, 9_223_372_036_854_775_808, u64::MAX] {
        let result = plan_sem_create(
            &state,
            &SemCreate {
                semaphore: "s".to_owned(),
                capacity,
                generation: "g".to_owned(),
            },
            NOW,
            hash("sha1"),
        );
        assert!(
            matches!(result, Err(SemPlanError::Record { .. })),
            "capacity {capacity}: {result:?}"
        );
    }
}

#[test]
fn empty_sem_acquisition_has_no_plan_or_hash() {
    for format in FORMATS {
        let state = state(format, &[]);
        let hashes = Cell::new(0);
        let result = plan_sem_acquire(&state, &acquire("job", &[]), NOW, |bytes| {
            hashes.set(hashes.get() + 1);
            blob_oid(format, bytes)
        });
        assert_eq!(
            (result.map_err(|error| error.to_string()), hashes.get()),
            (Err("sem acquire needs a <name>".to_owned()), 0),
            "{format}"
        );
    }
}

#[test]
fn invalid_semaphore_names_are_usage_errors_before_planning() {
    let mut failures = Vec::new();
    for format in FORMATS {
        let state = state(format, &[sem("s", "2", vec![])]);
        for name in ["", ".bad", "a/b", "é"] {
            let hashes = Cell::new(0);
            let hash = |bytes: &[u8]| {
                hashes.set(hashes.get() + 1);
                blob_oid(format, bytes)
            };
            let create = SemCreate {
                semaphore: name.to_owned(),
                capacity: 1,
                generation: "g".to_owned(),
            };
            let release = SemRelease {
                semaphore: name.to_owned(),
                job: "job".to_owned(),
                record: None,
                acquisition: None,
                generation: "g".to_owned(),
            };
            let expected = format!("semaphore name '{name}' must match [A-Za-z0-9][A-Za-z0-9._-]*");
            for (operation, result) in [
                (
                    "create",
                    plan_sem_create(&state, &create, NOW, hash).map(|_| ()),
                ),
                (
                    "acquire",
                    plan_sem_acquire(
                        &state,
                        &acquire("job", &[("s", None), (name, None)]),
                        NOW,
                        hash,
                    )
                    .map(|_| ()),
                ),
                (
                    "release",
                    plan_sem_release(&state, &release, NOW, hash).map(|_| ()),
                ),
                ("delete", plan_sem_delete(&state, name, NOW).map(|_| ())),
                ("show", view_sem(&state, name, NOW).map(|_| ())),
            ] {
                let actual = result.map_err(|error| error.to_string());
                if actual.as_ref().err() != Some(&expected) {
                    failures.push(format!("{format} {operation} {name:?}: {actual:?}"));
                }
            }
            if hashes.get() != 0 {
                failures.push(format!("{format} {name:?}: {} hash calls", hashes.get()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Acquisition to capacity, then release, then show: each plan carries the
/// generation entry and a verify of the metadata.
#[test]
fn acquire_to_capacity_release_and_show() {
    for format in FORMATS {
        let mut current = state(format, &[sem("s", "2", vec![])]);
        for job in ["j1", "j2"] {
            let mut request = acquire(job, &[("s", None)]);
            request.generation = job.to_owned();
            let planned = plan_sem_acquire(&current, &request, NOW, hash(format)).expect("plan");
            let fresh = blob_oid(format, format!("generation {job}\n").as_bytes());
            let slot = format!(
                "schema: git-locks-slot/1\nsemaphore: s\njob: {job}\nholder: h\nclaimed: 1000000\nexpires: 1001000\nacquisition: q-{job}\n"
            );
            let slot_oid = blob_oid(format, slot.as_bytes());
            assert_eq!(
                transitions(&planned.plan),
                [
                    (
                        format!("sem/s/slots/{job}"),
                        transition(None, write(&slot_oid))
                    ),
                    (
                        "sem/s/gen".to_owned(),
                        transition(oid_of(&current, "sem/s/gen"), write(&fresh))
                    ),
                    (
                        "sem/s/meta".to_owned(),
                        transition(oid_of(&current, "sem/s/meta"), After::Verify)
                    ),
                ],
                "{format} {job}"
            );
            current = applied(format, &current, &planned);
        }
        let full = plan_sem_acquire(&current, &acquire("j3", &[("s", None)]), NOW, hash(format))
            .expect("plan");
        assert_eq!(
            full.decision,
            SemDecision::Refused(SemRefusal::Capacity {
                semaphore: "s".to_owned(),
                capacity: 2,
                live: 2
            })
        );

        let mut released = SemRelease {
            semaphore: "s".to_owned(),
            job: "j1".to_owned(),
            record: None,
            acquisition: Some("q-j1".to_owned()),
            generation: "h".to_owned(),
        };
        let planned = plan_sem_release(&current, &released, NOW, hash(format)).expect("plan");
        assert_eq!(
            transitions(&planned.plan),
            [
                (
                    "sem/s/slots/j1".to_owned(),
                    transition(oid_of(&current, "sem/s/slots/j1"), After::Delete)
                ),
                (
                    "sem/s/gen".to_owned(),
                    transition(
                        oid_of(&current, "sem/s/gen"),
                        write(&blob_oid(format, b"generation h\n"))
                    )
                ),
                (
                    "sem/s/meta".to_owned(),
                    transition(oid_of(&current, "sem/s/meta"), After::Verify)
                ),
            ]
        );
        current = applied(format, &current, &planned);
        released.generation = "i".to_owned();
        assert_eq!(
            plan_sem_release(&current, &released, NOW, hash(format))
                .expect("plan")
                .decision,
            SemDecision::Nothing {
                semaphore: "s".to_owned(),
                job: "j1".to_owned(),
                superseded: false
            }
        );

        let view = view_sem(&current, "s", NOW)
            .expect("view")
            .expect("present");
        assert_eq!((view.capacity, view.live), (2, 1));
        assert_eq!(view.generation, oid_of(&current, "sem/s/gen"));
        let jobs: Vec<&str> = view.slots.iter().map(|slot| slot.job.as_str()).collect();
        assert_eq!(jobs, ["j2"]);
    }
}

// ---------------------------------------------------------------- edges

#[test]
fn an_expired_slot_is_evicted_in_the_plan_that_admits_a_new_one() {
    for format in FORMATS {
        let state = state(format, &[sem("s", "1", vec![expired("x")])]);
        let planned = plan_sem_acquire(&state, &acquire("j", &[("s", None)]), NOW, hash(format))
            .expect("plan");
        let entries = transitions(&planned.plan);
        assert_eq!(
            entries.first(),
            Some(&(
                "sem/s/slots/x".to_owned(),
                transition(oid_of(&state, "sem/s/slots/x"), After::Delete)
            ))
        );
        assert!(matches!(planned.decision, SemDecision::Acquired(_)));
    }
}

/// Full semaphores at capacities 1, 2 and 5 refuse a new job.
/// An empty semaphore at maximum capacity accepts the maximum slot count.
#[test]
fn n_live_slots_admit_no_new_job_at_capacity_n() {
    for capacity in [1_u64, 2, 5] {
        let slots: Vec<(String, String)> = (0..capacity)
            .map(|n| {
                (
                    format!("sem/s/slots/x{n}"),
                    format!(
                        "schema: git-locks-slot/1\nsemaphore: s\njob: x{n}\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a\n"
                    ),
                )
            })
            .collect();
        let mut rows = rows(&[sem("s", &capacity.to_string(), vec![])]);
        rows.extend(slots);
        let state = state_of("sha1", &rows);
        let planned = plan_sem_acquire(&state, &acquire("j", &[("s", None)]), NOW, hash("sha1"))
            .expect("plan");
        assert_eq!(
            planned.decision,
            SemDecision::Refused(SemRefusal::Capacity {
                semaphore: "s".to_owned(),
                capacity,
                live: capacity
            }),
            "capacity {capacity}"
        );
    }
    let limit = "9223372036854775807";
    let state = state(
        "sha1",
        &[Sem {
            name: "s",
            capacity: leak(limit),
            slots: &[],
        }],
    );
    let planned = plan_sem_acquire(
        &state,
        &acquire("j", &[("s", Some(4_294_967_295))]),
        NOW,
        hash("sha1"),
    )
    .expect("plan");
    let SemDecision::Acquired(grants) = planned.decision else {
        panic!(
            "a maximal count fits the maximal capacity: {:?}",
            planned.decision
        );
    };
    assert_eq!(
        (grants[0].capacity, grants[0].live, grants[0].count),
        (9_223_372_036_854_775_807, 4_294_967_295, 4_294_967_295)
    );
}

fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

/// A stored semaphore for one test; a test may leak its fixture.
fn sem(name: &'static str, capacity: &str, slots: Vec<Slot>) -> Sem {
    Sem {
        name,
        capacity: leak(capacity),
        slots: slots.leak(),
    }
}

const fn expired(job: &'static str) -> Slot {
    Slot {
        job,
        expires: NOW,
        count: None,
    }
}

const fn live(job: &'static str) -> Slot {
    Slot {
        job,
        expires: 2_000_000,
        count: None,
    }
}

#[test]
fn a_refresh_keeps_the_acquisition_and_a_reacquisition_after_expiry_mints_one() {
    for format in FORMATS {
        for (slot, kept) in [(live("j"), true), (expired("j"), false)] {
            let state = state(format, &[sem("s", "1", vec![slot])]);
            let planned =
                plan_sem_acquire(&state, &acquire("j", &[("s", None)]), NOW, hash(format))
                    .expect("plan");
            let SemDecision::Acquired(grants) = &planned.decision else {
                panic!("admitted: {:?}", planned.decision);
            };
            let expected = if kept { "a-j" } else { "q-j" };
            assert_eq!(grants[0].acquisition, expected, "{format} kept {kept}");
            assert_eq!(
                transitions(&planned.plan)[0],
                (
                    "sem/s/slots/j".to_owned(),
                    transition(oid_of(&state, "sem/s/slots/j"), write(&grants[0].record))
                ),
                "one transition, old to new"
            );
        }
    }
}

/// A request over several semaphores is admitted entirely or refused
/// entirely: the last semaphore lacks room, so nothing is planned for the
/// first either.
#[test]
fn several_semaphores_are_admitted_entirely_or_refused_entirely() {
    for format in FORMATS {
        let state = state(
            format,
            &[
                sem("a", "2", vec![expired("y")]),
                sem("b", "2", vec![live("x")]),
            ],
        );
        let refused = plan_sem_acquire(
            &state,
            &acquire("j", &[("a", Some(2)), ("b", Some(2))]),
            NOW,
            hash(format),
        )
        .expect("plan");
        assert_eq!(
            refused.decision,
            SemDecision::Refused(SemRefusal::Capacity {
                semaphore: "b".to_owned(),
                capacity: 2,
                live: 1
            })
        );
        assert_eq!(refused.plan.transitions().count(), 0);
        assert!(refused.blobs.is_empty());

        let admitted = plan_sem_acquire(
            &state,
            &acquire("j", &[("a", Some(2)), ("b", Some(1))]),
            NOW,
            hash(format),
        )
        .expect("plan");
        let entries: Vec<String> = transitions(&admitted.plan)
            .into_iter()
            .map(|(entry, _)| entry)
            .collect();
        assert_eq!(
            entries,
            [
                "sem/a/slots/y",
                "sem/a/slots/j",
                "sem/a/gen",
                "sem/a/meta",
                "sem/b/slots/j",
                "sem/b/gen",
                "sem/b/meta"
            ]
        );
        let slot = blob_oid(
            format,
            b"schema: git-locks-slot/2\nsemaphore: a\njob: j\nholder: h\nclaimed: 1000000\nexpires: 1001000\nacquisition: q-j\ncount: 2\n",
        );
        assert!(admitted.blobs.contains_key(&slot), "the weighted record");
    }
}

/// A stored `count: 02` reads as 2, as `decimal_uint` reads it in the Bash
/// reference (`docs/decisions/weighted-semaphore-admission.md`), and a
/// refresh rewrites it canonically with its count kept.
#[test]
fn a_leading_zero_stored_count_reads_as_decimal_and_a_refresh_writes_it_canonically() {
    let format = "sha1";
    let mut rows = rows(&[sem("s", "3", vec![])]);
    rows.push((
        "sem/s/slots/j".to_owned(),
        "schema: git-locks-slot/2\nsemaphore: s\njob: j\nholder: h\nclaimed: 1\nexpires: 2000000\nacquisition: a-j\ncount: 02\n".to_owned(),
    ));
    let state = state_of(format, &rows);
    let view = view_sem(&state, "s", NOW).expect("view").expect("present");
    assert_eq!((view.live, view.slots[0].count), (2, 2));
    let planned =
        plan_sem_acquire(&state, &acquire("j", &[("s", None)]), NOW, hash(format)).expect("plan");
    let SemDecision::Acquired(grants) = &planned.decision else {
        panic!("admitted: {:?}", planned.decision);
    };
    assert_eq!((grants[0].count, grants[0].live), (2, 2));
    let record = planned
        .blobs
        .get(&grants[0].record)
        .expect("the new record");
    assert!(
        String::from_utf8_lossy(record).ends_with("\ncount: 2\n"),
        "{}",
        String::from_utf8_lossy(record)
    );
}

#[test]
fn malformed_requests_are_errors_not_decisions() {
    let state = state("sha1", &[sem("s", "9", vec![])]);
    for count in [0, 4_294_967_296] {
        assert_eq!(
            plan_sem_acquire(
                &state,
                &acquire("j", &[("s", Some(count))]),
                NOW,
                hash("sha1")
            ),
            Err(SemPlanError::Count {
                semaphore: "s".to_owned(),
                count
            })
        );
    }
    assert_eq!(
        plan_sem_acquire(
            &state,
            &acquire("j", &[("s", None), ("s", Some(2))]),
            NOW,
            hash("sha1")
        ),
        Err(SemPlanError::Duplicate("s".to_owned()))
    );
    let mut bad = acquire("j", &[("s", None)]);
    bad.holder = "two\nlines".to_owned();
    assert!(matches!(
        plan_sem_acquire(&state, &bad, NOW, hash("sha1")),
        Err(SemPlanError::Record { .. })
    ));
    let mut same = acquire("j", &[("s", None)]);
    same.generation = "s".to_owned();
    assert_eq!(
        plan_sem_acquire(&state, &same, NOW, hash("sha1")),
        Err(SemPlanError::Generation("s".to_owned())),
        "the stored generation text is `generation s`"
    );
}

#[test]
fn delete_removes_metadata_generation_and_expired_slots() {
    let format = "sha1";
    let state = state(format, &[sem("s", "2", vec![expired("y")])]);
    let planned = plan_sem_delete(&state, "s", NOW).expect("plan");
    assert_eq!(
        transitions(&planned.plan),
        [
            (
                "sem/s/meta".to_owned(),
                transition(oid_of(&state, "sem/s/meta"), After::Delete)
            ),
            (
                "sem/s/gen".to_owned(),
                transition(oid_of(&state, "sem/s/gen"), After::Delete)
            ),
            (
                "sem/s/slots/y".to_owned(),
                transition(oid_of(&state, "sem/s/slots/y"), After::Delete)
            ),
        ]
    );
    assert!(planned.blobs.is_empty());
}

// ---------------------------------------------------------------- property

/// Apply `planned` to `state`: every expectation must hold, and every write
/// must name a blob of the plan. Returns the successor's rows.
fn apply(state: &State, planned: &SemPlanned) -> Vec<(String, String)> {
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
        .map(|(name, (_, bytes))| {
            (
                String::from_utf8(name).expect("UTF-8 entry"),
                String::from_utf8(bytes).expect("UTF-8 record"),
            )
        })
        .collect()
}

fn applied(format: &str, state: &State, planned: &SemPlanned) -> State {
    state_of(format, &apply(state, planned))
}

const JOBS: [&str; 4] = ["a", "b", "c", "d"];
const NAMES: [&str; 2] = ["p", "q"];

/// A random root that passes the mutation mode: up to two semaphores of small
/// capacity with weighted and expired slots, so capacity is often reached.
fn random_state(random: &mut Bytes, format: &str) -> Option<State> {
    const EXPIRES: [u64; 4] = [NOW - 1, NOW, NOW + 1, 2_000_000];
    let mut rows = Vec::new();
    for name in NAMES {
        if random.below(4) == 0 {
            continue;
        }
        let capacity = 1 + random.below(4);
        rows.push((format!("sem/{name}/gen"), format!("generation {name}\n")));
        rows.push((
            format!("sem/{name}/meta"),
            format!(
                "schema: git-locks-sem/1\nsemaphore: {name}\ncapacity: {capacity}\ncreated: 1\n"
            ),
        ));
        for job in JOBS {
            if random.below(2) == 0 {
                continue;
            }
            let count = 1 + random.below(3);
            let (schema, count) = if count == 1 {
                ("git-locks-slot/1", String::new())
            } else {
                ("git-locks-slot/2", format!("count: {count}\n"))
            };
            rows.push((
                format!("sem/{name}/slots/{job}"),
                format!(
                    "schema: {schema}\nsemaphore: {name}\njob: {job}\nholder: h\nclaimed: 1\nexpires: {}\nacquisition: a-{job}\n{count}",
                    EXPIRES[random.below(EXPIRES.len())]
                ),
            ));
        }
    }
    let state = state_of(format, &rows);
    validate_relations(&state, NOW, |path: &str| blob_oid(format, path.as_bytes()))
        .ok()
        .map(|()| state)
}

/// A random acquire (over one or two semaphores, weighted or not), release,
/// create or delete.
fn random_plan(
    random: &mut Bytes,
    format: &str,
    state: &State,
) -> Result<SemPlanned, SemPlanError> {
    let job = JOBS[random.below(JOBS.len())];
    let name = NAMES[random.below(NAMES.len())];
    match random.below(6) {
        0..=2 => {
            let mut names = vec![name];
            if random.below(2) == 0 {
                names.push(NAMES[1 - NAMES.iter().position(|n| *n == name).expect("a name")]);
            }
            let claims: Vec<(&str, Option<u64>)> = names
                .into_iter()
                .map(|name| {
                    let count = [None, Some(1), Some(2), Some(3)][random.below(4)];
                    (name, count)
                })
                .collect();
            plan_sem_acquire(state, &acquire(job, &claims), NOW, hash(format))
        }
        3 => plan_sem_release(
            state,
            &SemRelease {
                semaphore: name.to_owned(),
                job: job.to_owned(),
                record: None,
                acquisition: [None, Some(format!("a-{job}")), Some("x".to_owned())]
                    [random.below(3)]
                .clone(),
                generation: "g".to_owned(),
            },
            NOW,
            hash(format),
        ),
        4 => plan_sem_create(
            state,
            &SemCreate {
                semaphore: name.to_owned(),
                capacity: 1 + u64::try_from(random.below(3)).expect("small"),
                generation: "g".to_owned(),
            },
            NOW,
            hash(format),
        ),
        _ => plan_sem_delete(state, name, NOW),
    }
}

/// Every plan, applied to its random root, leaves a root the mutation mode of
/// `validate_relations` accepts, so no plan exceeds a capacity; a refusal or
/// a `nothing` plans nothing.
#[test]
fn every_semaphore_plan_preserves_the_invariants_of_its_random_root() {
    let mut random = Bytes(0x2545_F491_4F6C_DD1D);
    let (mut roots, mut admitted, mut refused, mut full) = (0, 0, 0, 0);
    for round in 0..4_000 {
        let format = FORMATS[round % 2];
        let Some(state) = random_state(&mut random, format) else {
            continue;
        };
        roots += 1;
        let planned = random_plan(&mut random, format, &state)
            .unwrap_or_else(|error| panic!("round {round}: {error}"));
        match &planned.decision {
            SemDecision::Refused(refusal) => {
                refused += 1;
                full += usize::from(matches!(refusal, SemRefusal::Capacity { .. }));
                assert_eq!(planned.plan.transitions().count(), 0, "round {round}");
                continue;
            }
            SemDecision::Nothing { .. } => {
                assert_eq!(planned.plan.transitions().count(), 0, "round {round}");
                continue;
            }
            _ => admitted += 1,
        }
        let successor = applied(format, &state, &planned);
        assert_eq!(
            validate_relations(&successor, NOW, |path: &str| blob_oid(
                format,
                path.as_bytes()
            )),
            Ok(()),
            "round {round}: {:?} on {state:?}",
            planned.decision
        );
    }
    assert!(
        roots > 2_000 && admitted > 500 && refused > 500 && full > 200,
        "the generator must reach every verdict: {roots} roots, {admitted} admitted, {refused} refused, {full} full"
    );
}
