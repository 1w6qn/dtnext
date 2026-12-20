use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::grant::grant_activity_rewards;
use super::{
    TABLE, activity_state, activity_window, detail, flat_expiries,
    require_type, response_checkin, rewards_from_record, state_object,
    write_activity,
};
use crate::RuleError;

pub const ACTIVITY_ID: &str = "act1checkin";
const BUCKET: &str = "CHECKIN_ALL_PLAYER";
const RECEIVED: i64 = 0;
const AVAILABLE: i64 = 1;
const DISABLED: i64 = 2;
const NONE: i64 = -1;

fn config<'a>(package: &'a Package, activity_id: &str, now: i64) -> Result<Record<'a>, RuleError> {
    require_type(package, activity_id, BUCKET)?;
    activity_window(package, activity_id, now)?;
    detail(package, "AllPlayerCheckinData", activity_id)
        .ok_or_else(|| RuleError::bad_request(format!("活动 {activity_id} 没有全服签到配置")))
}

fn public_behaviors(config: Record<'_>) -> Result<BTreeMap<&str, Record<'_>>, RuleError> {
    let rows = config
        .list("PubBhvs")
        .ok_or_else(|| RuleError::internal("全服签到配置缺少 PubBhvs"))?;
    let mut behaviors = BTreeMap::new();
    for index in 0..rows.len() {
        let row = rows
            .table(index)
            .and_then(|row| row.table("Value"))
            .ok_or_else(|| RuleError::internal("全服行为配置无效"))?;
        let id = row
            .str("AllBehaviorId")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("全服行为缺少 AllBehaviorId"))?;
        if behaviors.insert(id, row).is_some() {
            return Err(RuleError::internal(format!("全服行为重复: {id}")));
        }
    }
    Ok(behaviors)
}

fn threshold(row: Record<'_>) -> Result<i64, RuleError> {
    row.i64("RequiringValue")
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal("全服行为门槛无效"))
}

fn status(statuses: &Map<String, Value>, id: &str) -> Result<i64, RuleError> {
    statuses.get(id).map_or(Ok(NONE), |value| {
        value
            .as_i64()
            .filter(|value| matches!(*value, NONE | RECEIVED | AVAILABLE | DISABLED))
            .ok_or_else(|| RuleError::internal(format!("全服行为领取状态无效: {id}")))
    })
}

fn progress(records: &Map<String, Value>, id: &str) -> Result<i64, RuleError> {
    records.get(id).map_or(Ok(0), |value| {
        value
            .as_i64()
            .filter(|value| *value >= 0)
            .ok_or_else(|| RuleError::internal(format!("全服签到行为进度无效: {id}")))
    })
}

pub(super) fn sync(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    totals: Option<&BTreeMap<String, i64>>,
) -> Result<Map<String, Value>, RuleError> {
    let behaviors = public_behaviors(config(package, activity_id, now)?)?;
    let mut activity = activity_state(state, BUCKET, activity_id)?;
    let mut records = state_object(activity.get("allRecord").cloned(), "全服行为记录")?;
    let mut statuses = state_object(activity.get("allRewardStatus").cloned(), "全服行为奖励")?;
    for (id, row) in behaviors {
        let recorded = progress(&records, id)?;
        let total = totals
            .and_then(|totals| totals.get(id))
            .copied()
            .unwrap_or(0);
        let current = recorded.max(total);
        records.insert(id.to_string(), Value::from(current));
        let previous = status(&statuses, id)?;
        let next = match previous {
            RECEIVED | AVAILABLE => previous,
            _ if current >= threshold(row)? => AVAILABLE,
            _ => DISABLED,
        };
        statuses.insert(id.to_string(), Value::from(next));
    }
    activity.insert("allRecord".to_string(), Value::Object(records));
    activity.insert("allRewardStatus".to_string(), Value::Object(statuses));
    activity
        .entry("personalRecord")
        .or_insert_with(|| Value::Object(Map::new()));
    activity
        .entry("history")
        .or_insert_with(|| Value::Array(Vec::new()));
    write_activity(state, BUCKET, activity_id, activity)?;
    Ok(Map::new())
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    all_behavior_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    let config = config(package, activity_id, now)?;
    let behaviors = public_behaviors(config)?;
    let row = behaviors
        .get(all_behavior_id)
        .copied()
        .ok_or_else(|| RuleError::bad_request("未知全服签到行为"))?;
    let mut activity = activity_state(state, BUCKET, activity_id)?;
    let mut statuses = state_object(activity.get("allRewardStatus").cloned(), "全服行为奖励")?;
    match status(&statuses, all_behavior_id)? {
        RECEIVED => return Ok(response_checkin(&[])),
        AVAILABLE => {}
        _ => return Err(RuleError::bad_request("全服签到行为奖励尚未开放")),
    }

    let rewards = rewards_from_record(package, row, "Rewards")?;
    let items = grant_activity_rewards(
        state,
        package,
        now,
        activity_id,
        &rewards,
        Some(&flat_expiries(config)),
    )?;
    statuses.insert(all_behavior_id.to_string(), Value::from(RECEIVED));
    activity.insert("allRewardStatus".to_string(), Value::Object(statuses));
    write_activity(state, BUCKET, activity_id, activity)?;
    Ok(response_checkin(&items))
}

/// 内容包行为端点没有关卡字段。首通与重复作战的绑定来自 2023 年「未来序曲」活动公告。
pub fn record_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    used_assist: bool,
) -> Result<Option<&'static str>, RuleError> {
    let (public_id, personal_id) = match stage_id {
        "act25side_st01" => ("act1checkin_all_1", "act1checkin_1"),
        "act25side_10" => ("act1checkin_all_2", "act1checkin_2"),
        _ => return Ok(None),
    };
    let Some(basic) = package.record(TABLE, "BasicInfo", ACTIVITY_ID) else {
        return Ok(None);
    };
    let (Some(start), Some(end)) = (basic.i64("StartTime"), basic.i64("EndTime")) else {
        return Ok(None);
    };
    if !(start..=end).contains(&now) {
        return Ok(None);
    }
    let behavior_config = config(package, ACTIVITY_ID, now)?;
    let behaviors = public_behaviors(behavior_config)?;
    if !behaviors.contains_key(public_id) {
        return Err(RuleError::internal(format!(
            "全服签到配置缺少行为: {public_id}"
        )));
    }
    let mut activity = activity_state(state, BUCKET, ACTIVITY_ID)?;
    let mut personal = state_object(activity.get("personalRecord").cloned(), "个人行为记录")?;
    let current = progress(&personal, personal_id)?;
    if behaviors[public_id].bool("RequireRepeatCompletion") != Some(true) && current > 0 {
        return Ok(None);
    }
    personal.insert(
        personal_id.to_string(),
        Value::from(current.saturating_add(1)),
    );
    if stage_id == "act25side_10" && used_assist {
        let id = "act1checkin_3";
        let current = progress(&personal, id)?;
        personal.insert(id.to_string(), Value::from(current.saturating_add(1)));
    }
    activity.insert("personalRecord".to_string(), Value::Object(personal));
    write_activity(state, BUCKET, ACTIVITY_ID, activity)?;
    Ok(Some(public_id))
}
