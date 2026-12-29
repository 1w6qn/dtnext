use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::StandardBattleStage;
use crate::activities::shared::currency::ShopCoin;
use super::content::{active_id, FAVOR, ORIGINAL, RERUN, TYPE};

pub(crate) const RETRO: &str = "permanent_sidestory_23_Zwillingsturme_im_Herbst";
const COIN: &str = "act29side_token_erin";
const FRAGMENTS: [&str; 4] = [
    "act29side_frag_1",
    "act29side_frag_2",
    "act29side_frag_3",
    "act29side_frag_4",
];

fn original_item(id: &str) -> (&str, &str) {
    id.strip_suffix("_rep_1")
        .map_or((ORIGINAL, id), |id| (RERUN, id))
}

pub(crate) fn grant_activity_item(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    let (activity, id) = original_item(&reward.id);
    if FRAGMENTS.contains(&id) {
        let path = ["activity", TYPE, activity, "fragmentBag", &reward.id];
        let count = state.get_i64_or_zero(&path);
        state.set_i64(&path, count.saturating_add(reward.count))?;
    } else if id == COIN {
        let shop = format!("shop_{activity}");
        ShopCoin::new(&shop, ["activity", TYPE, activity, "actCoin"])
            .credit_mirrors(state, reward.count)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

crate::activities::shared::side_story::story_stages! {
    "act29side_", RETRO;
    active: active_id,
    entries: ["act29side_st01", "act29side_ex01", "act29side_s01"],
    favor: FAVOR,
}

pub(crate) fn require_battle_drops(
    package: &Package, stage: &StandardBattleStage, started_at: i64,
) -> RuleResult {
    if !stage_belongs(&stage.stage_id) { return Ok(()) }
    let Some(edition) = active_id(package, started_at) else { return Ok(()) };
    let mut ids = Vec::new();
    for row in stage.drop_entries.iter().filter(|entry| entry.drop_type == 9) {
        let id = row.item_id.as_str();
        let (owner, base) = original_item(id);
        RuleError::internal_if(owner != edition || !FRAGMENTS.contains(&base), "额外节符与活动期次不符")?;
        ids.push(id);
    }
    crate::battle::drop_patterns::event_items(
        package, edition, &stage.stage_id, started_at, dtnext_rules_core::stage::COMPLETE_STATE, &ids, None,
    ).map(|_| ())
}

pub(crate) fn adjust_stage_drops(
    DropRound { package, started_at, stage, .. }: DropRound<'_>, drops: &mut Drops,
) {
    if !stage_belongs(&stage.stage_id) { return; }
    let active = active_id(package, started_at);
    for rewards in [&mut drops.first, &mut drops.normal, &mut drops.additional] {
        rewards.retain(|reward| {
            let (edition, base) = original_item(&reward.id);
            (base != COIN && !FRAGMENTS.contains(&base)) || Some(edition) == active
        });
    }
}
