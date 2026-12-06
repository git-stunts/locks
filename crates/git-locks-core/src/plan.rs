//! The transition plan: one final transition per entry against one observed root.
//!
//! Follows `plan_set` (`lib/060-the-transition-plan.sh`). Every statement says
//! what an entry holds now (an object ID, or absent) and what it should hold
//! after (an object ID, absent, or unchanged: a verify). Two statements about
//! one entry must agree on the expectation, and a later statement may only
//! sharpen an earlier verify into a change. [`Plan::redirect`] is the one way to
//! turn a planned delete into a write, which the Bash reference does by
//! assigning `T_AFTER` directly in `plan_claim`; it runs the same checks.

use std::collections::BTreeMap;
use std::fmt;

/// What an entry should hold once the plan is published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    /// The entry names this object ID.
    Write(String),
    /// The entry is absent.
    Delete,
    /// The entry is unchanged; publication only requires its expectation.
    Verify,
}

/// The final transition of one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    /// The object ID the entry is expected to hold in the observed root, or `None`
    /// for absent. The plan records it; publication enforces it.
    pub before: Option<String>,
    /// What the entry holds afterward.
    pub after: After,
}

/// Two statements about one entry that cannot both hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanConflict {
    /// The statements expect different current values.
    TwoExpectations(Vec<u8>),
    /// The statements ask for different results, neither a verify.
    TwoTransitions(Vec<u8>),
    /// A redirect names an entry with no planned transition to redirect.
    NothingToRedirect(Vec<u8>),
}

impl fmt::Display for PlanConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, entry) = match self {
            Self::TwoExpectations(entry) => ("two expectations for", entry),
            Self::TwoTransitions(entry) => ("two transitions for", entry),
            Self::NothingToRedirect(entry) => ("nothing to redirect for", entry),
        };
        write!(f, "{what} refs/locks/{}", String::from_utf8_lossy(entry))
    }
}

impl std::error::Error for PlanConflict {}

/// An ordered set of entry transitions against one observed root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    observed_root: Option<String>,
    order: Vec<Vec<u8>>,
    transitions: BTreeMap<Vec<u8>, Transition>,
}

impl Plan {
    /// An empty plan against `observed_root`, or against a store with no root.
    #[must_use]
    pub const fn new(observed_root: Option<String>) -> Self {
        Self {
            observed_root,
            order: Vec::new(),
            transitions: BTreeMap::new(),
        }
    }

    /// The root the plan was made against; publication expects it unchanged.
    #[must_use]
    pub fn observed_root(&self) -> Option<&str> {
        self.observed_root.as_deref()
    }

    /// State that `entry` holds `before` now and should hold `after`.
    ///
    /// # Errors
    ///
    /// Returns [`PlanConflict::TwoExpectations`] when an earlier statement
    /// expects another current value, and [`PlanConflict::TwoTransitions`] when
    /// it asks for another result and neither statement is a verify. The plan is
    /// unchanged on error.
    pub fn set(
        &mut self,
        entry: &[u8],
        before: Option<&str>,
        after: After,
    ) -> Result<(), PlanConflict> {
        let Some(planned) = self.transitions.get_mut(entry) else {
            self.order.push(entry.to_vec());
            self.transitions.insert(
                entry.to_vec(),
                Transition {
                    before: before.map(str::to_owned),
                    after,
                },
            );
            return Ok(());
        };
        if planned.before.as_deref() != before {
            return Err(PlanConflict::TwoExpectations(entry.to_vec()));
        }
        if planned.after == After::Verify {
            planned.after = after;
            return Ok(());
        }
        if after == After::Verify || after == planned.after {
            return Ok(());
        }
        Err(PlanConflict::TwoTransitions(entry.to_vec()))
    }

    /// Turn the planned transition of `entry` into a write of `oid`: a planned
    /// delete becomes the write, a verify sharpens into it, and the same write
    /// stands. This is how a re-claim hands a path that an eviction planned to
    /// delete to the new lock.
    ///
    /// # Errors
    ///
    /// Returns [`PlanConflict::NothingToRedirect`] when `entry` has no planned
    /// transition, [`PlanConflict::TwoExpectations`] when `before` differs from
    /// its expectation, and [`PlanConflict::TwoTransitions`] when it is planned
    /// to hold a different object ID. The plan is unchanged on error.
    pub fn redirect(
        &mut self,
        entry: &[u8],
        before: Option<&str>,
        oid: &str,
    ) -> Result<(), PlanConflict> {
        let Some(planned) = self.transitions.get_mut(entry) else {
            return Err(PlanConflict::NothingToRedirect(entry.to_vec()));
        };
        if planned.before.as_deref() != before {
            return Err(PlanConflict::TwoExpectations(entry.to_vec()));
        }
        match &planned.after {
            After::Write(planned_oid) if planned_oid != oid => {
                Err(PlanConflict::TwoTransitions(entry.to_vec()))
            }
            _ => {
                planned.after = After::Write(oid.to_owned());
                Ok(())
            }
        }
    }

    /// The planned transition of `entry`, if any.
    #[must_use]
    pub fn transition(&self, entry: &[u8]) -> Option<&Transition> {
        self.transitions.get(entry)
    }

    /// Every planned transition, in the order its entry was first stated.
    pub fn transitions(&self) -> impl Iterator<Item = (&[u8], &Transition)> {
        self.order
            .iter()
            .map(|entry| (entry.as_slice(), &self.transitions[entry]))
    }
}
