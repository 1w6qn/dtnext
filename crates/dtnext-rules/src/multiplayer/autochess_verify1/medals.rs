use dtnext_data::Package;
use dtnext_rules_core::activity::window::event_open;
use dtnext_rules_core::medal::{param_num, saved_progress, saved_target};
use dtnext_state::PlayerState;

use super::super::autochess::medals::settle;
use super::ID;
use crate::RuleError;

pub(super) fn record(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    promotions: i64,
    cleared_mode: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    if promotions <= 0 && cleared_mode.is_none() {
        return Ok(Vec::new());
    }
    if !event_open(pkg, ID, now) {
        return Ok(Vec::new());
    }

    settle(state, pkg, now, ID, |state, def| {
        let delta = match def.template.as_str() {
            "ActivityAutoChessCharChessUpgrade" => promotions,
            "ActivityAutoChessPassGame" => {
                i64::from(cleared_mode.is_some_and(|mode| def.params.get(2).is_some_and(|id| id == mode)))
            }
            _ => return None,
        };
        if delta <= 0 {
            return None;
        }
        let target = saved_target(state, &def.id).unwrap_or_else(|| param_num(&def.params, 1, 0));
        let current = saved_progress(state, &def.id).saturating_add(delta);
        Some((current, target))
    })
}
