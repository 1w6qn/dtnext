use crate::rlv2::{self as engine, choice::cursor_node};
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum RelicSelection {
    Native,
    Archive,
    Collapse,
    Copper,
    Grid,
}

#[derive(Clone, Copy)]
pub(in crate::rlv2) enum PoolPhase<'a> {
    Preview,
    Resolve(&'a str),
    Support,
}

impl RelicSelection {
    pub(in crate::rlv2) fn pool(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
        theme: &str, kind: &str, now: i64, phase: PoolPhase<'_>,
    ) -> RuleResult<Vec<String>> {
        let pool = match (self, kind, phase) {
            (Self::Archive, _, _) => engine::rogue_2_archive::pool(state, pkg, detail, current, kind),
            (Self::Collapse, "relic", PoolPhase::Resolve(_)) =>
                engine::rogue_3_chaos::relic_pool(state, detail, current, now),
            (Self::Copper, "relic", PoolPhase::Preview | PoolPhase::Resolve(_)) =>
                engine::rogue_5_mechanics::relic_pool(state, detail, current, false),
            (Self::Grid, "relic", PoolPhase::Preview) => Vec::new(),
            (Self::Grid, "relic", PoolPhase::Resolve(choice)) => {
                let source = if choice.starts_with("choice_ro6_startbuff_") { choice }
                    else { engine::rogue_6_relics::encounter_pool("", choice) };
                return Err(engine::rogue_6::reward_pools::missing(source));
            }
            (Self::Grid, "relic", PoolPhase::Support) => engine::rogue_6_relics::random_pool(state, detail, current),
            _ => engine::scene::item_pool(detail, theme, kind),
        };
        Ok(pool)
    }
}

pub(in crate::rlv2) fn project_item(pkg: &Package, theme: &str, current: &Value, item: &mut Value) {
    if let Some(variant) = item["id"].as_str()
        .and_then(|id| engine::rogue_6_difficulty::relic_variant(pkg, current, id))
    {
        item["id"] = json!(variant);
    }
    if theme == engine::rogue_3_story::THEME {
        if let (Some(cursor), Some(id), Some(count)) =
            (cursor_node(current), item["id"].as_str(), item["count"].as_i64())
        {
            item["count"] = json!(engine::rogue_3_totem::scale_node_reward(pkg, cursor.node, id, count));
        }
    }
}

pub(in crate::rlv2) use engine::rogue_2_events::encounter_relic;
pub(in crate::rlv2) use engine::rogue_2_commission::reward_items as add_commission_rewards;
pub(in crate::rlv2) use engine::rogue_1_battle::scene_rewards as theater_rewards;
pub(in crate::rlv2) use engine::rogue_4_story::handles_reward as grants_story_reward;
pub(in crate::rlv2) use engine::rogue_4_upgrade::rest_reward as badge_rest_reward;
pub(in crate::rlv2) use engine::rogue_3_story::choice_rewards as encounter_fixed_rewards;
pub(in crate::rlv2) use engine::rogue_3_exchange::reward as exchange_reward;
