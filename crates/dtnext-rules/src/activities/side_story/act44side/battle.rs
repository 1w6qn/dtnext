use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;
use crate::activities::shared::sidestory::{self, SideStoryStages};
use crate::battle::{COMPLETE_STATE, StandardBattleStage};
use crate::grant::RewardBundle;

use super::{
    FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN, RETRO, content, edition_at, passed,
    shop_currency,
};

const PREFIX: &str = "act44side_";

pub fn stage_belongs(stage: &str) -> bool {
    STAGES.belongs(stage)
}

pub(super) fn archive_open(package: &Package, now: i64) -> bool {
    sidestory::archive_open(package, RETRO, now)
}

const STAGES: SideStoryStages = SideStoryStages {
    prefix: PREFIX,
    zone_prefixes: [ORIGINAL, RERUN],
    retro: RETRO,
};

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    STAGES.is_retro(package, stage, now, || edition_at(package, now, false))
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    STAGES.open(package, stage, now, || edition_at(package, now, false))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage_belongs(stage)
        || (passed(state, MAIN_ENTRY)
            && (!retro_stage(package, stage, now)
                || state
                    .get(&["retro", "block", RETRO, "open"])
                    .is_some_and(|flag| flag == true || flag == 1)))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    sidestory::seed_open_entries(
        state,
        package,
        now,
        [
            "act44side_st01",
            "act44side_ex01",
            "act44side_s01",
            "act44side_sp01",
        ],
        stage_open,
        player_stage_open,
    )
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage_belongs(&stage.stage_id) && edition_at(package, now, false) == Some(ORIGINAL) {
        if let Some(suffix) = stage.zone_id.strip_prefix(RERUN) {
            stage.zone_id = format!("{ORIGINAL}{suffix}");
        }
    }
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    stage_belongs(stage)
        && edition_at(package, started_at, false).is_some()
        && FAVOR_CHARACTERS.contains(&char_id)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix(PREFIX) else {
        return;
    };
    let activity_currency = |reward: &RewardBundle| {
        reward.id.starts_with("act44side_token_ticket")
            || reward.id.starts_with("act44side_token_information")
    };
    first.retain(|reward| !activity_currency(reward));
    normal.retain(|reward| !activity_currency(reward));
    let Some(edition) = edition_at(package, started_at, false) else {
        return;
    };
    let Some((_, coin)) = shop_currency(edition) else {
        return;
    };
    // 掉落展示表仅标记物品类型，数量取两期关卡的公开奖励。
    let count = match suffix {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" | "sp01" => 60,
        "06" | "07" | "08" | "s03" | "sp02" => 80,
        "ex07" | "ex08" | "s04" | "sp03" => 100,
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    if matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08"
    ) && rank >= 2
    {
        let count = if rank >= COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
        if let Some((rumor, item_type)) = content::token(package, edition) {
            normal.push(RewardBundle::new(rumor, count, item_type));
        }
    }
}
