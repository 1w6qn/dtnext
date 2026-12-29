use super::super::common;
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) struct ActionContext<'a, Output = ()> {
    pub(in crate::rlv2) state: &'a mut PlayerState,
    pub(in crate::rlv2) current: Value,
    pub(in crate::rlv2) player: Value,
    pub(in crate::rlv2) outcome: Output,
}

// Keep only the source node and its entry conditions for scene selectors.
// The live player owns all subsequent mutations, including nested events.
pub(in crate::rlv2) fn take_player(current: &mut Value) -> RuleResult<Value> {
    let player = current.get_mut("player").map(Value::take).ok_or_else(common::no_run)?;
    common::ensure_active(&player)?;
    current["player"] = json!({
        "cursor": player["cursor"],
        "state": player["state"],
        "trace": player["trace"],
        "toEnding": player["toEnding"],
        "property": player["property"],
    });
    Ok(player)
}

impl<'a, Output: Default> ActionContext<'a, Output> {
    pub(in crate::rlv2) fn open(state: &'a mut PlayerState, mut current: Value) -> RuleResult<Self> {
        let player = take_player(&mut current)?;
        Ok(Self { state, current, player, outcome: Output::default() })
    }
}

impl<'a> ActionContext<'a> {
    pub(in crate::rlv2) fn load(state: &'a mut PlayerState) -> RuleResult<Self> {
        let current = common::require_current(state)?;
        Self::open(state, current)
    }
}
