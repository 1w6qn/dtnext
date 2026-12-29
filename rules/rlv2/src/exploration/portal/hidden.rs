//! Hidden-area return commits the exact recorded origin. Concrete constructors
//! retain their native map IDs and topic-specific reveal/reward rules.

mod rogue_2;
mod rogue_4;

use dtnext_rules_core::prelude::*;

pub(crate) use rogue_2::{enter_rogue_2, require_rogue_2_layout};
pub(crate) use rogue_4::enter_hidden;

pub(crate) fn leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    let map_id = some_or!(current["map"]["zones"][zone.to_string()]["id"].as_str(), return Ok(false));
    let theme = current["game"]["theme"].as_str();
    let rules = theme.and_then(crate::exploration::policy::for_theme).map(|rules| &rules.portal);
    let hidden_alias = rules.is_some_and(|rules| (rules.hidden_alias)(map_id));
    if (!map_id.starts_with("zone_portal_") && !hidden_alias)
        || matches!(map_id, "zone_portal_travel_1" | rogue_4::NONRETURNING_TERMINAL)
    {
        return Ok(false);
    }
    let origin = crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone.to_string()]);
    player["cursor"] = match origin {
        Some(origin) => json!({"zone":origin["returnZone"],"position":origin["returnPosition"]}),
        None => super::trace_origin(player, zone)
            .or_bad_request("隐藏区域缺少来源位置")?,
    };
    if let Some(rules) = rules {
        (rules.after_hidden)(state, pkg, current, player)?;
    }
    crate::ext::ext_remove(state, &["rlv2", "portal", "hidden", &zone.to_string()])?;
    Ok(true)
}
