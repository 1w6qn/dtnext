//! Common expedition route transactions and ordered transition hooks.

pub(crate) mod policy;

use crate::{current_theme, runtime::profile::Topic};
use dtnext_rules_core::prelude::*;
use policy::ExpeditionRules;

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
    let current = state.get(&["rlv2", "current"]).or_bad_request("当前没有进行中的探索")?;
    rules(current["game"]["theme"].as_str()).select(state, pkg, current, now, choice, leave)
}

pub fn confirm_expedition_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
) -> RuleResult {
    let theme = current_theme(state);
    rules(theme.as_deref()).confirm(state, pkg, now)
}

/// Called by the floor transition after its pre-arrival effects.
pub(crate) fn prepare_deferred_return(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    rules(current["game"]["theme"].as_str()).prepare_deferred(state, pkg, current)
}

/// Called within the existing arrival transaction; do not start a second draft.
pub(crate) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    rules(current["game"]["theme"].as_str()).arrive(state, pkg, current, player, now)
}
