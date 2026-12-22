use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::tables::ACTIVITY_TABLE;
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::Archive;
use super::content::{active_id, FAVOR, ORIGINAL, RERUN, TYPE};

pub(crate) const RETRO: &str = "permanent_sidestory_23_Zwillingsturme_im_Herbst";
const ENTRY_STAGE: &str = "main_01-10";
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

crate::activities::shared::sidestory::story_stages! {
    "act29side_", [RERUN, ORIGINAL], Archive::Activity(RETRO);
    active: active_id,
    entered: |state| crate::activities::shared::sidestory::stage_cleared(state, ENTRY_STAGE),
    allowed: |state, _, archived| !archived || retro::block_open(state, RETRO),
    entries: ["act29side_st01", "act29side_ex01", "act29side_s01"],
    favor: FAVOR,
}

pub(crate) fn require_battle_drops(package: &Package, stage: &str, started_at: i64, _first: bool) -> RuleResult {
    if !stage_belongs(stage) { return Ok(()); }
    let Some(edition) = active_id(package, started_at) else { return Ok(()) };
    let root = package.record(ACTIVITY_TABLE, "StageRewardsData", edition)
        .or_internal("原包缺少活动额外奖励目录")?;
    if root.list("StageRewardsDict").into_iter().flat_map(|list| list.records())
        .find(|entry| entry.str("Key") == Some(stage)).and_then(|r| r.list("Value"))
        .is_some_and(|items| !items.is_empty())
    {
        // This source contains only DisplayDetailRewards, no awarded fragment
        // counts or draw weights. Do not substitute community frequencies.
        return Err(RuleError::internal(format!("原包 StageRewardsDict 只有节符展示，没有数量或权重：{edition}/{stage}")));
    }
    Ok(())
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
