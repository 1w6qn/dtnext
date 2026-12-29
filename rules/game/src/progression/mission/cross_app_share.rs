use crate::grant::grant_rewards_with_chars;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::RewardDecodeError;

pub struct ConfirmShareMission {
    pub share_mission_id: String,
}

pub struct ShareRewards {
    pub items: Vec<Value>,
}

pub fn confirm_share_mission(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ConfirmShareMission,
) -> RuleResult<ShareRewards> {
    let state = player.state;
    let mission_id = command.share_mission_id.as_str();
    RuleError::reject_if(mission_id.is_empty(), "分享任务 ID 不能为空")?;
    let row = package
        .record("mission_table", "CrossAppShareMissions", mission_id)
        .or_bad_request("未知分享任务")?;
    RuleError::internal_if(
        row.str("ShareMissionId") != Some(mission_id),
        "分享任务配置主键不一致",
    )?;
    let start = row.require_i64("StartTime")?;
    let end = row.require_i64("EndTime")?;
    RuleError::reject_if(
        now < start || (end >= 0 && now > end),
        "分享任务不在开放时间内",
    )?;
    // 现有内容包没有条件模板。未知条件不能被当作无条件发奖。
    if row.str("CondTemplate").is_some_and(|name| !name.is_empty())
        || row.list("CondParam").is_some_and(|list| list.len() != 0)
    {
        return Err(RuleError::internal("分享任务包含未支持的条件"));
    }
    let limit = row.require_i64("LimitCount")?;
    RuleError::internal_if(limit < 0, "分享任务次数上限无效")?;

    let count_path = ["share", "shareMissions", mission_id, "counter"];
    let count = match state.get(&count_path) {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|count| (0..=i64::from(i32::MAX)).contains(count))
            .or_internal("分享任务次数无效")?,
    };
    if (limit > 0 && count >= limit) || count == i64::from(i32::MAX) {
        return Ok(ShareRewards { items: Vec::new() });
    }
    let rewards = reward_bundles(package, row)?;
    state.try_update(|next| {
        let items = grant_rewards_with_chars(next, package, now, &rewards)?.reward_items;
        crate::reward_claim::mark(next, &count_path, count + 1, "按分享次数上限领取分享任务奖励")?;
        Ok(ShareRewards { items })
    })
}

fn reward_bundles(package: &Package, mission: Record<'_>) -> RuleResult<Vec<RewardBundle>> {
    let list = some_or!(mission.list("RewardsList"), return Ok(Vec::new()));
    RewardBundle::try_from_list(package, list).map_err(|error| {
        RuleError::internal(match error {
            RewardDecodeError::InvalidRecord => "分享任务奖励格式无效",
            RewardDecodeError::MissingId => "分享任务奖励缺少物品 ID",
            RewardDecodeError::InvalidCount => "分享任务奖励数量无效",
            RewardDecodeError::InvalidType => "分享任务奖励物品类型无效",
        })
    })
}
