//! Common expedition route transactions and ordered transition hooks.
use super::{current_theme, runtime::{RunTxn, profile::Topic}};
use dtnext_rules_core::prelude::*;
use policy::ExpeditionRules;

pub(in crate::rlv2) mod policy;

fn rules(theme: Option<&str>) -> ExpeditionRules {
    theme.and_then(Topic::parse)
        .map_or(policy::UNSUPPORTED, |topic| topic.profile().expedition)
}

pub fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult<Vec<Value>> {
    RunTxn::apply(state, |candidate| {
        let current = candidate.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
        rules(current["game"]["theme"].as_str()).select(candidate, pkg, current, now, choice, leave)
    })
}

pub fn confirm_expedition_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult {
    RunTxn::apply(state, |candidate| {
        let theme = current_theme(candidate);
        rules(theme.as_deref()).confirm(candidate, pkg, now)
    })
}

/// Called by the floor transition after its pre-arrival effects.
pub(in crate::rlv2) fn prepare_deferred_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    rules(current["game"]["theme"].as_str()).prepare_deferred(state, pkg, current)
}

/// Called within the existing arrival transaction; do not start a second draft.
pub(in crate::rlv2) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    rules(current["game"]["theme"].as_str()).arrive(state, pkg, current, player, now)
}
