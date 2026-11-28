use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::battle::{self, StandardBattleStage, COMPLETE_STATE};
use crate::grant::RewardBundle;
use crate::RuleError;

use super::{
    cleared, content::Activity, ACTIVITY_ID, ACTIVITY_TYPE, COIN_PATH, FIRST_BATTLE, MAIN_STAGE,
    SECOND_BATTLE, SHOP_ID,
};

const COIN_ID: &str = "act53side_token_photo";
const SHOP_COIN: [&str; 3] = ["tshop", SHOP_ID, "coin"];
const CAMPAIGN_COUNT: [&str; 4] = ["activity", ACTIVITY_TYPE, ACTIVITY_ID, "campaignCnt"];
const FAVOR: [&str; 4] = [
    "char_1015_aglna2",
    "char_4235_thumpy",
    "char_4237_jcinta",
    "char_4236_tmslot",
];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act53side_")
}

pub(crate) fn standard_stage(stage: &str) -> bool {
    stage_belongs(stage) && !matches!(stage, FIRST_BATTLE | SECOND_BATTLE)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    package
        .record("stage_table", "StageValidInfo", stage)
        .is_some_and(|row| {
            matches!((row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
        })
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    cleared(state, MAIN_STAGE)
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    package
        .record("activity_table", "BasicInfo", ACTIVITY_ID)
        .is_some_and(|row| {
            matches!((row.i64("StartTime"), row.i64("RewardEndTime")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
        })
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    standard_stage(stage) && FAVOR.contains(&char_id) && stage_open(package, stage, started_at)
}

pub(super) fn initialize(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    sync_currency(state)?;
    if !state.contains(&CAMPAIGN_COUNT) {
        state.set_i64(&CAMPAIGN_COUNT, 0)?;
    }
    state.set_value(
        &["activity", ACTIVITY_TYPE, ACTIVITY_ID, "favorList"],
        json!(FAVOR),
    )?;

    let Some(mut stage_ids) = package.keys("stage_table", "Stages") else {
        return Ok(());
    };
    stage_ids.sort_unstable();
    for stage_id in stage_ids.into_iter().filter(|id| standard_stage(id)) {
        // 客户端用静态开放时间隐藏分期关卡，先补齐已满足条件的入口，跨期开启时无需重打前置。
        let path = ["dungeon", "stages", stage_id.as_str()];
        if !state.contains(&path) {
            if let Some(stage) = battle::resolve_stage(package, &stage_id) {
                if battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
                    state.set_value(&path, battle::default_stage_state(&stage_id))?;
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn sync_currency(state: &mut PlayerState) -> Result<(), RuleError> {
    credit_currency(state, 0)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN_ID {
        return Ok(false);
    }
    credit_currency(state, reward.count)?;
    Ok(true)
}

fn credit_currency(state: &mut PlayerState, count: i64) -> Result<(), RuleError> {
    let shop = state.get_i64(&SHOP_COIN);
    let activity = state.get_i64(&COIN_PATH);
    // 旧发奖路径把道具单独发到仓库。两个活动余额是镜像，仓库余额只迁入一次。
    let inventory = state.inventory_count(COIN_ID).max(0);
    let balance = shop
        .or(activity)
        .unwrap_or(0)
        .checked_add(inventory)
        .and_then(|balance| balance.checked_add(count))
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("旅行者的背包余额无效"))?;
    if !state.contains(&["tshop", SHOP_ID]) {
        state.set_value(&["tshop", SHOP_ID], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&SHOP_COIN, balance)?;
    state.set_i64(&COIN_PATH, balance)?;
    if inventory > 0 {
        state.remove_value_with_delta(&["inventory", COIN_ID])?;
    }
    Ok(())
}

pub(crate) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    first_pass: bool,
) -> Result<Option<Value>, RuleError> {
    super::refresh(state, package, now)?;
    if !first_pass {
        return Ok(None);
    }
    let Some(activity) = Activity::load(package, ACTIVITY_ID) else {
        return Ok(None);
    };
    // TO-5 打开旅行小记第二篇；入口动画表还记录 TO-ST-3 的第三篇提示。
    Ok((stage_id == activity.entry_stage_id || stage_id == "act53side_05"
        || activity.update_stage_id.as_deref() == Some(stage_id))
        .then(|| json!({"path":"act53sideUnlockStage","payload":{"actId":ACTIVITY_ID,"stageId":stage_id}})))
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    started_at: i64,
    kills: i64,
) -> Result<(), RuleError> {
    if kills <= 0 {
        return Ok(());
    }
    let Some(activity) = Activity::load(package, ACTIVITY_ID) else {
        return Ok(());
    };
    if stage_id == activity.campaign_stage_id
        && stage_open(package, stage_id, started_at)
        && (1..=activity.campaign_enemy_count).contains(&kills)
        && kills > state.get_i64(&CAMPAIGN_COUNT).unwrap_or(0)
    {
        state.set_i64(&CAMPAIGN_COUNT, kills)?;
    }
    Ok(())
}

pub(crate) fn adjust_drops(
    package: &Package,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(name) = stage.stage_id.strip_prefix("act53side_") else {
        return;
    };
    let Some(activity) = Activity::load(package, ACTIVITY_ID) else {
        return;
    };
    // 关卡表仅标记活动币掉落类别，首通数量来自国服关卡报酬表。
    let first_count = match name {
        "01" | "02" | "03" => 30,
        "04" | "05" | "ex01" | "ex02" => 40,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" => 60,
        "08" | "09" | "ex07" | "ex08" | "s03" | "s04" => 80,
        "mo01" => 100,
        _ => 0,
    };
    first.retain_mut(|reward| {
        if reward.id != activity.coin_id {
            return true;
        }
        reward.count = first_count;
        first_count > 0
    });
    normal.retain(|reward| reward.id != activity.coin_id);
    let count = if rank == COMPLETE_STATE {
        stage.ap_cost
    } else {
        stage.ap_cost / 2
    };
    if count > 0
        && stage
            .drop_entries
            .iter()
            .any(|entry| entry.item_id == activity.coin_id && entry.drop_type == 2)
    {
        normal.push(RewardBundle::new(activity.coin_id, count, "ACTIVITY_ITEM"));
    }
}
