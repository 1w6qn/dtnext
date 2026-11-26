use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::battle::{self, StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::RuleError;

use super::{
    content, edition_at, passed, shop_currency, FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN,
    RETRO,
};

const PREFIX: &str = "act44side_";

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(PREFIX)
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && edition_at(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
        && package.record("retro_table", "StageList", stage).is_some()
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, stage, now));
    };
    let open = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(ORIGINAL)
                .or_else(|| zone.strip_prefix(RERUN))
        })
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
        .is_some_and(|zone| {
            matches!((zone.i64("StartTs"), zone.i64("EndTs")),
                (Some(start), Some(end)) if (start..=end).contains(&now))
        });
    Some(open)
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
    for stage in [
        "act44side_st01",
        "act44side_ex01",
        "act44side_s01",
        "act44side_sp01",
    ] {
        let path = ["dungeon", "stages", stage];
        if !state.contains(&path)
            && stage_open(package, stage, now) == Some(true)
            && player_stage_open(state, package, stage, now)
            && battle::resolve_stage_at(package, stage, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(stage))?;
        }
    }
    Ok(())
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
