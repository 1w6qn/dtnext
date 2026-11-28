use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::RuleError;

const ITEM_TYPE: &str = "enum__Torappu_ItemType";

/// 官方任务定义绑定计数与奖励；当前名片和活动分享配置均为无限计数、无奖励。
pub fn confirm_share_mission(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mission_id: &str,
) -> Result<Vec<Value>, RuleError> {
    if mission_id.is_empty() {
        return Err(RuleError::bad_request("分享任务 ID 不能为空"));
    }
    let row = package
        .record("mission_table", "CrossAppShareMissions", mission_id)
        .ok_or_else(|| RuleError::bad_request("未知分享任务"))?;
    if row.str("ShareMissionId") != Some(mission_id) {
        return Err(RuleError::internal("分享任务配置主键不一致"));
    }
    let start = row.i64("StartTime").unwrap_or(0);
    let end = row.i64("EndTime").unwrap_or(0);
    if now < start || (end >= 0 && now > end) {
        return Err(RuleError::bad_request("分享任务不在开放时间内"));
    }
    // 现有内容包没有条件模板。未知条件不能被当作无条件发奖。
    if row.str("CondTemplate").is_some_and(|name| !name.is_empty())
        || row.list("CondParam").is_some_and(|list| list.len() != 0)
    {
        return Err(RuleError::internal("分享任务包含未支持的条件"));
    }
    let limit = row.i64("LimitCount").unwrap_or(0);
    if limit < 0 {
        return Err(RuleError::internal("分享任务次数上限无效"));
    }

    let count_path = ["share", "shareMissions", mission_id, "counter"];
    let count = match state.get(&count_path) {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|count| (0..=i64::from(i32::MAX)).contains(count))
            .ok_or_else(|| RuleError::internal("分享任务次数无效"))?,
    };
    if (limit > 0 && count >= limit) || count == i64::from(i32::MAX) {
        return Ok(Vec::new());
    }
    let rewards = reward_bundles(package, row)?;
    let mut next = state.fork();
    let items = grant_rewards_with_chars(&mut next, package, now, &rewards)?.reward_items;
    next.set_i64(&count_path, count + 1)?;
    *state = next;
    Ok(items)
}

fn reward_bundles(package: &Package, mission: Record<'_>) -> Result<Vec<RewardBundle>, RuleError> {
    let Some(list) = mission.list("RewardsList") else {
        return Ok(Vec::new());
    };
    (0..list.len())
        .map(|index| {
            let reward = list
                .table(index)
                .ok_or_else(|| RuleError::internal("分享任务奖励格式无效"))?;
            let id = reward
                .str("Id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::internal("分享任务奖励缺少物品 ID"))?;
            let count = reward
                .i64("Count")
                .filter(|&count| count > 0)
                .ok_or_else(|| RuleError::internal("分享任务奖励数量无效"))?;
            let ty = reward
                .i64("Type")
                .and_then(|value| package.enum_name(ITEM_TYPE, value))
                .filter(|&ty| ty != "NONE")
                .ok_or_else(|| RuleError::internal("分享任务奖励物品类型无效"))?;
            Ok(RewardBundle::new(id, count, ty))
        })
        .collect()
}
