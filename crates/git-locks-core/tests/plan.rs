//! The transition plan mirrors `plan_set` (`lib/060-the-transition-plan.sh`),
//! and the re-claim that `plan_claim` (`lib/090-claim-planning.sh`) performs by
//! assigning `T_AFTER` directly goes through the named redirect instead.

use git_locks_core::{After, Plan, PlanConflict, Transition};

const ROOT: &str = "1111111111111111111111111111111111111111";
const OLD: &str = "2222222222222222222222222222222222222222";
const NEW: &str = "3333333333333333333333333333333333333333";
const OTHER: &str = "4444444444444444444444444444444444444444";

fn write(oid: &str) -> After {
    After::Write(oid.to_owned())
}

fn transition(before: Option<&str>, after: After) -> Transition {
    Transition {
        before: before.map(str::to_owned),
        after,
    }
}

#[test]
fn a_plan_keeps_its_observed_root_and_first_statement_order() {
    let mut plan = Plan::new(Some(ROOT.to_owned()));
    assert_eq!(plan.observed_root(), Some(ROOT));
    plan.set(b"paths/b", Some(OLD), After::Delete)
        .expect("first");
    plan.set(b"jobs/a", None, write(NEW)).expect("second");
    plan.set(b"paths/b", Some(OLD), After::Verify)
        .expect("a verify agrees");
    let order: Vec<&[u8]> = plan.transitions().map(|(entry, _)| entry).collect();
    assert_eq!(order, [&b"paths/b"[..], b"jobs/a"]);
    assert_eq!(Plan::new(None).observed_root(), None);
}

#[test]
fn two_different_expectations_for_one_entry_are_refused() {
    let mut plan = Plan::new(None);
    plan.set(b"jobs/a", Some(OLD), After::Verify)
        .expect("first");
    let conflict = plan.set(b"jobs/a", None, write(NEW)).unwrap_err();
    assert_eq!(conflict, PlanConflict::TwoExpectations(b"jobs/a".to_vec()));
    assert_eq!(
        conflict.to_string(),
        "two expectations for refs/locks/jobs/a"
    );
    assert_eq!(
        plan.transition(b"jobs/a"),
        Some(&transition(Some(OLD), After::Verify)),
        "unchanged on error"
    );
}

#[test]
fn two_different_results_for_one_entry_are_refused() {
    for (first, second) in [
        (write(NEW), write(OTHER)),
        (write(NEW), After::Delete),
        (After::Delete, write(NEW)),
    ] {
        let mut plan = Plan::new(None);
        plan.set(b"jobs/a", Some(OLD), first.clone())
            .expect("first");
        let conflict = plan.set(b"jobs/a", Some(OLD), second.clone()).unwrap_err();
        assert_eq!(
            conflict,
            PlanConflict::TwoTransitions(b"jobs/a".to_vec()),
            "{first:?} then {second:?}"
        );
        assert_eq!(
            conflict.to_string(),
            "two transitions for refs/locks/jobs/a"
        );
        assert_eq!(
            plan.transition(b"jobs/a"),
            Some(&transition(Some(OLD), first))
        );
    }
}

#[test]
fn a_verify_sharpens_into_a_change_and_a_later_verify_or_repeat_agrees() {
    let mut plan = Plan::new(None);
    plan.set(b"jobs/a", Some(OLD), After::Verify)
        .expect("verify");
    plan.set(b"jobs/a", Some(OLD), write(NEW)).expect("sharpen");
    assert_eq!(
        plan.transition(b"jobs/a"),
        Some(&transition(Some(OLD), write(NEW)))
    );
    plan.set(b"jobs/a", Some(OLD), After::Verify)
        .expect("a later verify agrees");
    plan.set(b"jobs/a", Some(OLD), write(NEW))
        .expect("the same change agrees");
    assert_eq!(
        plan.transition(b"jobs/a"),
        Some(&transition(Some(OLD), write(NEW)))
    );
}

#[test]
fn a_redirect_hands_an_entry_planned_for_deletion_to_the_new_lock() {
    // An expired lock in the way is terminated whole, then the wanted path it
    // held passes to the re-claiming lock's new record.
    let mut plan = Plan::new(Some(ROOT.to_owned()));
    plan.set(b"jobs/old", Some(OLD), After::Delete)
        .expect("terminate the job");
    plan.set(b"paths/p", Some(OLD), After::Delete)
        .expect("terminate its path");
    plan.set(b"jobs/new", None, write(NEW))
        .expect("the new lock");
    plan.redirect(b"paths/p", Some(OLD), NEW).expect("redirect");
    assert_eq!(
        plan.transition(b"paths/p"),
        Some(&transition(Some(OLD), write(NEW)))
    );
    assert_eq!(
        plan.transition(b"jobs/old"),
        Some(&transition(Some(OLD), After::Delete))
    );
    plan.redirect(b"paths/p", Some(OLD), NEW)
        .expect("the same redirect again agrees");
}

#[test]
fn a_redirect_that_contradicts_a_different_planned_change_is_refused() {
    let mut plan = Plan::new(None);
    plan.set(b"paths/p", Some(OLD), write(OTHER))
        .expect("another write");
    let conflict = plan.redirect(b"paths/p", Some(OLD), NEW).unwrap_err();
    assert_eq!(conflict, PlanConflict::TwoTransitions(b"paths/p".to_vec()));
    assert_eq!(
        plan.transition(b"paths/p"),
        Some(&transition(Some(OLD), write(OTHER)))
    );

    let conflict = plan.redirect(b"paths/p", None, OTHER).unwrap_err();
    assert_eq!(conflict, PlanConflict::TwoExpectations(b"paths/p".to_vec()));

    let conflict = plan.redirect(b"paths/q", Some(OLD), NEW).unwrap_err();
    assert_eq!(
        conflict,
        PlanConflict::NothingToRedirect(b"paths/q".to_vec())
    );
    assert_eq!(plan.transition(b"paths/q"), None);
}

#[test]
fn only_a_redirect_turns_a_planned_delete_into_a_write() {
    let mut plan = Plan::new(None);
    plan.set(b"paths/p", Some(OLD), After::Delete)
        .expect("delete");
    assert!(plan.set(b"paths/p", Some(OLD), write(NEW)).is_err());
    plan.redirect(b"paths/p", Some(OLD), NEW).expect("redirect");
    assert!(
        plan.set(b"paths/p", Some(OLD), After::Delete).is_err(),
        "a redirected entry cannot fall back to a delete"
    );
}

#[test]
fn a_redirect_sharpens_a_verify_as_set_does() {
    let mut plan = Plan::new(None);
    plan.set(b"paths/p", Some(OLD), After::Verify)
        .expect("verify");
    plan.redirect(b"paths/p", Some(OLD), NEW).expect("sharpen");
    assert_eq!(
        plan.transition(b"paths/p"),
        Some(&transition(Some(OLD), write(NEW)))
    );
}
