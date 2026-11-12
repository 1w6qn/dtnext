//! 回溯（retro）域：事相结晶解锁插曲、回溯轨迹奖励、通行证奖励。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/retro/retro-manager.ts：
//! - unlockRetroBlock：消耗 RetroUnlockCost 个事相结晶（retro.coin），把块置 locked=0/open=1；
//!   未知块、已解锁、结晶不足均拒绝（响应 result=1，不写档）；
//! - getRetroTrailReward：按 retro_table.RetroTrailList[retroId].TrailRewardList 找奖励，
//!   用「StageList 各关 dungeon.stages[stageId].state 之和（单关封顶 3 星）」校验 StarCount 门槛，
//!   已领（retro.trail[retroId][rewardId] 非 0）幂等；
//! - getRetroPassReward：官方内容包没有 retroData.rewards 这份手工数据，恒回空列表（已知缺口）。
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::grant::RewardBundle;
use crate::item::{item_type_name, ITEM_TYPE_ENUM};
use crate::{GrantedItem, RuleError};

/// 回溯表名。
pub const RETRO_TABLE: &str = "retro_table";
/// 回溯表根记录类名（顶层标量：InitRetroCoin / RetroCoinPerWeek / RetroUnlockCost 等）。
pub const RETRO_ROOT_CLASS: &str = "clz_Torappu_RetroStageTable";
/// 轨迹奖励容器字段。
pub const RETRO_TRAIL_LIST: &str = "RetroTrailList";

const DEFAULT_UNLOCK_COST: i64 = 1;

/// 解锁插曲的结果。
#[derive(Debug, Clone)]
pub struct RetroUnlockOutcome {
    pub unlocked: bool,
    pub coin: i64,
}

/// 读解锁成本（缺表回退 1）。
pub fn retro_unlock_cost(package: &Package) -> i64 {
    package
        .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
        .and_then(|root| root.i64("RetroUnlockCost"))
        .map(|v| v.max(0))
        .unwrap_or(DEFAULT_UNLOCK_COST)
}

/// 解锁一个回溯插曲（消耗事相结晶）。
pub fn unlock_retro_block(
    state: &mut PlayerState,
    package: &Package,
    retro_id: &str,
) -> Result<RetroUnlockOutcome, RuleError> {
    if retro_id.is_empty() || !state.contains(&["retro", "block", retro_id]) {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin: state.get_i64(&["retro", "coin"]).unwrap_or(0),
        });
    }
    let open = state
        .get_i64(&["retro", "block", retro_id, "open"])
        .unwrap_or(0);
    let coin = state.get_i64(&["retro", "coin"]).unwrap_or(0);
    if open == 1 {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let cost = retro_unlock_cost(package);
    if cost > 0 && coin < cost {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let left = coin - cost;
    state.set_i64(&["retro", "coin"], left)?;
    state.set_i64(&["retro", "block", retro_id, "locked"], 0)?;
    state.set_i64(&["retro", "block", retro_id, "open"], 1)?;
    Ok(RetroUnlockOutcome {
        unlocked: true,
        coin: left,
    })
}

/// 读某关星级（dungeon.stages[stageId].state，缺省 0，封顶 3）。
fn stage_stars(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
        .clamp(0, 3)
}

/// 取轨迹奖励定义：(starCount, itemId, count, typeName)。
fn trail_reward(
    package: &Package,
    retro_id: &str,
    reward_id: &str,
) -> Option<(i64, String, i64, String)> {
    let record = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id)?;
    let list = record.list("TrailRewardList")?;
    for i in 0..list.len() {
        let Some(item) = list.table(i) else { continue };
        if item.str("TrailRewardId") != Some(reward_id) {
            continue;
        }
        let star = item.i64("StarCount").unwrap_or(0).max(0);
        let reward = item.table("RewardItem")?;
        let id = reward.str("Id")?.to_string();
        let count = reward.i64("Count").unwrap_or(1).max(1);
        let ty_num = reward.i64("Type").unwrap_or(0);
        let ty = item_type_name(package, &id)
            .or_else(|| package.enum_name(ITEM_TYPE_ENUM, ty_num).map(|s| s.to_string()))
            .unwrap_or_else(|| "MATERIAL".to_string());
        return Some((star, id, count, ty));
    }
    None
}

/// 读轨迹关卡列表（retro_table.RetroTrailList[retroId].StageList）。
fn trail_stages(package: &Package, retro_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(record) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id) else {
        return out;
    };
    if let Some(list) = record.list("StageList") {
        for i in 0..list.len() {
            if let Some(stage) = list.str(i) {
                out.push(stage.to_string());
            }
        }
    }
    out
}

/// 领取一个回溯轨迹奖励；未达标/已领/未知奖励回空列表。
pub fn retro_trail_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
    reward_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some((star_need, item_id, count, ty)) = trail_reward(package, retro_id, reward_id) else {
        return Ok(Vec::new());
    };
    if star_need > 0 {
        let mut stars: i64 = 0;
        for stage in trail_stages(package, retro_id) {
            stars += stage_stars(state, &stage);
        }
        if stars < star_need {
            return Ok(Vec::new());
        }
    }
    let path = ["retro", "trail", retro_id, reward_id];
    if state.get_i64(&path).unwrap_or(0) != 0 {
        return Ok(Vec::new());
    }
    let bundle = RewardBundle::new(item_id.clone(), count, ty.clone());
    // 走 grant_rewards 而不是 grant_reward：UNI_COLLECTION 在响应里按内容物展开（16 条 FURN），
    // 与参考实现 `items:get` 的展开口径一致；其它类型等价于单条发放。
    let items = crate::grant::grant_rewards(state, Some(package), now, std::slice::from_ref(&bundle))?;
    if items.is_empty() {
        tracing::warn!(
            item = item_id.as_str(),
            ty = ty.as_str(),
            "retro trail reward: unsupported item type, reward not claimed"
        );
        return Ok(Vec::new());
    }
    state.set_i64(&path, 1)?;
    Ok(items)
}

/// 通行证奖励：官方内容包没有 retroData.rewards 数据源，恒回空列表。
pub fn retro_pass_reward(
    _state: &mut PlayerState,
    _package: &Package,
    _now: i64,
    _retro_id: &str,
    _activity_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    Ok(Vec::new())
}
