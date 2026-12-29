//! One candidate state for an action. The shard, not the rule engine, owns durable commit and delivery.

mod action;
pub(crate) mod common;
pub(crate) mod opening;
pub(crate) mod pending;
pub(crate) mod profile;
pub(crate) mod push;
pub(crate) mod random;
pub(crate) mod seed;
pub(crate) mod statistics;

use dtnext_rules_core::prelude::*;

pub(crate) use action::{ActionContext, take_player};

/// A module acting on the full run takes ownership of the live player until it returns.
/// The preceding projection is used only for reads about the originating node.
pub(crate) fn with_player<T>(
    current: &mut Value,
    player: &mut Value,
    apply: impl FnOnce(&mut Value) -> T,
) -> T {
    std::mem::swap(&mut current["player"], player);
    let result = apply(current);
    std::mem::swap(&mut current["player"], player);
    result
}


pub(crate) enum Decision<T> {
    Commit(T),
    Unchanged(T),
}

pub(crate) struct RunTxn;

impl RunTxn {
    // Some commands reject a choice with Ok(unchanged). A savepoint is necessary
    // only there: errors already abort the enclosing shard request.
    pub(crate) fn decide<T>(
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

    pub(crate) fn resolve<T>(
        state: &mut PlayerState,
        pkg: &Package,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
    ) -> RuleResult<T> {
        super::common::require_current_settlement_policy(state, pkg)?;
        let result = apply(state)?;
        super::common::refresh_missions(state, pkg)?;
        Ok(result)
    }
}
