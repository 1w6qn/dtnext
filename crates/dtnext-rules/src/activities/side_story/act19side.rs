pub(crate) mod drops;
pub(crate) mod hidden;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::activities::shared::window::ActivityPeriod;
use dtnext_data::Package;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{self, Archive, SideStoryStages};
use crate::activities::shared::sidestory::battle as side_battle;
use dtnext_rules_core::stage::StandardBattleStage;
use crate::RuleError;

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
    STAGES.belongs(stage)
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    sidestory::stage_cleared(state, MAIN_ENTRY)
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        let Some(basic) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id) else {
            return false;
        };
        let start = basic.i64("StartTime").unwrap_or_default();
        let start = if *id == ORIGINAL && start == 1_656_993_600 {
            ORIGINAL_OPEN
        } else {
            start
        };
        start > 0
            && ActivityPeriod::from_rewards(reward_period)
                .end(basic)
                .is_some_and(|end| (start..=end).contains(&now))
    })
}

pub fn has_activity(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
}

const STAGES: SideStoryStages = SideStoryStages {
    prefix: "act19side_",
    zone_prefixes: [RERUN, ORIGINAL],
    retro: Archive::ListedStage(RETRO),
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
        || (entered(state)
            && (!retro_stage(package, stage, now)
                || retro::block_open(state, RETRO))
            && hidden::unlocked(state, stage))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for id in ["act19side_st01", "act19side_ex01", "act19side_s01", "act19side_s02"] {
        if state.contains(&["dungeon", "stages", id]) {
            continue;
        }
        // 未开启回溯或隐藏关时跳过战斗配置解析。表键与实际关卡不一致时仍以解析结果为准。
        if !player_stage_open(state, package, id, now)
            && [("stage_table", "Stages"), ("retro_table", "StageList")]
                .into_iter()
                .all(|(table, list)| {
                    package.record(table, list, id)
                        .and_then(|row| row.str("StageId"))
                        .is_none_or(|actual| actual == id)
                })
        {
            continue;
        }
        sidestory::seed_resolved_stage(state, id, |state| {
            crate::activities::shared::stages::resolve_player_stage_at(state, package, id, now).map(|(stage, _)| stage)
        })?;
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
    let coin = ShopCoin::new(&shop, ["activity", TYPE, id, "coin"]).balance(state);
    write_coin(state, id, &shop, coin)?;
    let favor: &[&str] = if edition_at(package, now, false) == Some(id) {
        &FAVOR
    } else {
        &[]
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(favor))?;
    for (key, default) in [("news", json!({})), ("campaignCnt", json!(0))] {
        let path = ["activity", TYPE, id, key];
        state.set_if_missing(&path, || default)?;
    }
    crate::activities::missions::refresh_act19side_missions(state, package, now)?;
    settle_activity_medals(state, package, now, ActivityScope::Act19Side)?;
    Ok(())
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, now: i64, char_id: &str) -> bool {
    side_battle::stage_favor_bonus(&FAVOR, char_id, || {
        stage_belongs(stage) && edition_at(package, now, false).is_some()
    })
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
    let coin = ShopCoin::new(&shop, ["activity", TYPE, id, "coin"]).balance(state);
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
    ShopCoin::new(shop, ["activity", TYPE, activity, "coin"]).write_mirrors(state, count)?;
    for (key, default) in [("info", json!([])), ("progressInfo", json!({}))] {
        let path = ["tshop", shop, key];
        state.set_if_missing(&path, || default)?;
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
    side_battle::clear_currency(first, normal, |id| {
        matches!(id, ORIGINAL_COIN | RERUN_COIN)
    });
    let Some(edition) = edition_at(package, started_at, false) else {
        return;
    };
    let coin = if edition == ORIGINAL {
        ORIGINAL_COIN
    } else {
        RERUN_COIN
    };
    if let Some(count) = crate::act9d0::first_coin_count(edition, &stage.stage_id) {
        first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    }
    if suffix.len() == 2 {
        normal.push(side_battle::ap_currency(coin, stage.ap_cost, rank));
    }
}
