//! One candidate state for an action. The shard, not the rule engine, owns durable commit and delivery.
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) mod opening;
pub(in crate::rlv2) mod profile;
pub(in crate::rlv2) mod pending;

pub(in crate::rlv2) enum Decision<T> {
    Commit(T),
    Unchanged(T),
}

pub(in crate::rlv2) struct RunTxn;

impl RunTxn {
    pub(in crate::rlv2) fn apply<T>(
        state: &mut PlayerState,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
    ) -> RuleResult<T> {
        Self::decide(state, |candidate| apply(candidate).map(Decision::Commit))
    }

    pub(in crate::rlv2) fn decide<T>(
        state: &mut PlayerState,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<Decision<T>>,
    ) -> RuleResult<T> {
        let mut candidate = state.fork();
        match apply(&mut candidate)? {
            Decision::Commit(result) => {
                *state = candidate;
                Ok(result)
            }
            Decision::Unchanged(result) => Ok(result),
        }
    }

    pub(in crate::rlv2) fn resolve<T>(
        state: &mut PlayerState,
        pkg: &Package,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
    ) -> RuleResult<T> {
        Self::apply(state, |candidate| {
            super::common::require_current_settlement_policy(candidate, pkg)?;
            let result = apply(candidate)?;
            super::common::refresh_missions(candidate, pkg)?;
            Ok(result)
        })
    }
}
