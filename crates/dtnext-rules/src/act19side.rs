//! 绿野幻梦首开、复刻和常驻别传的关卡与活动货币。

pub(crate) mod drops;
pub(crate) mod hidden;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::battle::{self, StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::{retro, RuleError};

pub(crate) const ORIGINAL: &str = "act19side";
pub(crate) const RERUN: &str = "act19sre";
pub(crate) const RETRO: &str = "permanent_sidestory_15_Dorothy's_Vision";
pub const MAIN_ENTRY: &str = "main_01-10";
const TYPE: &str = "TYPE_ACT9D0";
const ORIGINAL_COIN: &str = "act19side_token_reagents";
const RERUN_COIN: &str = "act19side_token_reagents_rep_1";
const FAVOR: [&str; 3] = ["char_4048_doroth", "char_1027_greyy2", "char_135_halo"];
// 首开内容表从 12:00 预载，官方公告和版本维护结束时间均为 16:00。
const ORIGINAL_OPEN: i64 = 1_657_008_000;

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act19side_")
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or_default()
        >= 2
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        let Some(basic) = package.record("activity_table", "BasicInfo", id) else {
            return false;
        };
        let end_field = if reward_period {
            "RewardEndTime"
        } else {
            "EndTime"
        };
        let start = basic.i64("StartTime").unwrap_or_default();
        let start = if *id == ORIGINAL && start == 1_656_993_600 {
            ORIGINAL_OPEN
        } else {
            start
        };
        start > 0
            && basic
                .i64(end_field)
                .is_some_and(|end| (start..=end).contains(&now))
    })
}

pub fn has_activity(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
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
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        })
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
        .is_some_and(|row| {
            matches!((row.i64("StartTs"), row.i64("EndTs")),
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
        || (entered(state)
            && (!retro_stage(package, stage, now)
                || retro::flag(state, &["retro", "block", RETRO, "open"]))
            && hidden::unlocked(state, stage))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for stage in [
        "act19side_st01",
        "act19side_ex01",
        "act19side_s01",
        "act19side_s02",
    ] {
        let path = ["dungeon", "stages", stage];
        if state.contains(&path) {
            continue;
        }
        if let Some((definition, _)) = battle::resolve_player_stage_at(state, package, stage, now) {
            if battle::stage_conditions_satisfied(state, &definition.unlock_conditions) {
                state.set_value(&path, battle::default_stage_state(stage))?;
            }
        }
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !entered(state) {
        return Ok(());
    }
    seed_stage_entries(state, package, now)?;
    if stage_open(package, "act19side_st01", now) == Some(true)
        && player_stage_open(state, package, "act19side_st01", now)
    {
        hidden::refresh(state, package)?;
    }
    let Some(id) = edition_at(package, now, true) else {
        return Ok(());
    };
    let shop = format!("shop_{id}");
    let balance = ["tshop", &shop, "coin"];
    let mirror = ["activity", TYPE, id, "coin"];
    let coin = state
        .get_i64(&balance)
        .or_else(|| state.get_i64(&mirror))
        .unwrap_or_default();
    write_coin(state, id, &shop, coin)?;
    let favor: &[&str] = if edition_at(package, now, false) == Some(id) {
        &FAVOR
    } else {
        &[]
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(favor))?;
    for (key, default) in [("news", json!({})), ("campaignCnt", json!(0))] {
        let path = ["activity", TYPE, id, key];
        if !state.contains(&path) {
            state.set_value(&path, default)?;
        }
    }
    crate::mission::refresh_act19side_missions(state, package, now)?;
    crate::medal_progress::settle_act19side_medals(state, package, now)?;
    Ok(())
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, now: i64, char_id: &str) -> bool {
    FAVOR.contains(&char_id) && stage_belongs(stage) && edition_at(package, now, false).is_some()
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let id = match reward.id.as_str() {
        ORIGINAL_COIN => ORIGINAL,
        RERUN_COIN => RERUN,
        _ => return Ok(false),
    };
    let shop = format!("shop_{id}");
    let balance = ["tshop", &shop, "coin"];
    let mirror = ["activity", TYPE, id, "coin"];
    let coin = state
        .get_i64(&balance)
        .or_else(|| state.get_i64(&mirror))
        .unwrap_or_default();
    let next = coin
        .checked_add(reward.count)
        .ok_or_else(|| RuleError::internal("神秘试剂数量溢出"))?;
    write_coin(state, id, &shop, next)?;
    Ok(true)
}

fn write_coin(
    state: &mut PlayerState,
    activity: &str,
    shop: &str,
    count: i64,
) -> Result<(), RuleError> {
    state.set_i64(&["tshop", shop, "coin"], count)?;
    state.set_i64(&["activity", TYPE, activity, "coin"], count)?;
    for (key, default) in [("info", json!([])), ("progressInfo", json!({}))] {
        let path = ["tshop", shop, key];
        if !state.contains(&path) {
            state.set_value(&path, default)?;
        }
    }
    Ok(())
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act19side_") else {
        return;
    };
    first.retain(|item| !matches!(item.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
    normal.retain(|item| !matches!(item.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
    let Some(edition) = edition_at(package, started_at, false) else {
        return;
    };
    let coin = if edition == ORIGINAL {
        ORIGINAL_COIN
    } else {
        RERUN_COIN
    };
    let count = match suffix {
        "01" | "02" => 30,
        "03" | "04" | "ex01" | "ex02" => 40,
        "05" => 50,
        "06" | "07" | "08" | "ex03" | "ex04" | "ex05" | "ex06" => 60,
        "ex07" | "ex08" => 80,
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    if suffix.len() == 2 {
        let count = if rank == COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    }
}
