use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::grant_activity_rewards;
use super::{
    activity_row_type, activity_state, detail, dict_entry, dict_value, game_day_key,
    granted_json, reward_from_record, write_activity, ROOT_CLASS, TABLE,
};
use crate::{random::next_f64, RewardBundle, RuleError};

const KIND: &str = "FLOAT_PARADE";

fn schedule<'a>(content: Record<'a>, id: &str, day: i64) -> Result<Record<'a>, RuleError> {
    usize::try_from(day)
        .ok()
        .and_then(|index| content.list("DailyDataDic")?.table(index))
        .filter(|row| row.i64("DayIndex").unwrap_or(0) == day)
        .ok_or_else(|| RuleError::internal(format!("洽谈会 {id} 缺少第 {} 日的日程", day + 1)))
}

fn signed_day(activity: &Map<String, Value>) -> Option<i64> {
    let day = activity.get("day")?.as_i64()?;
    let result = activity.get("result")?;
    (day > 0
        && !activity.get("canRaffle")?.as_bool()?
        && result["strategy"].as_i64().is_some_and(|id| id > 0)
        && result["eventId"].as_str().is_some_and(|id| !id.is_empty()))
    .then(|| day - 1)
}

fn day_path<'a>(id: &'a str, day: &'a str) -> [&'a str; 5] {
    ["dnExt", "floatParade", id, "signedDays", day]
}

fn advance_day(
    state: &mut PlayerState,
    id: &str,
    day: i64,
) -> Result<Map<String, Value>, RuleError> {
    let mut activity = activity_state(state, KIND, id)?;
    let signed = signed_day(&activity);
    let available = activity
        .get("canRaffle")
        .filter(|value| value.as_bool() == Some(true))
        .and_then(|_| activity.get("day")?.as_i64());
    if signed.or(available).is_some_and(|stored| stored >= day) {
        return Ok(activity);
    }
    // 官服导入档只公开最近一次结果。推进前保留这次实际签约。
    if let Some(signed) = signed {
        let key = signed.to_string();
        let path = day_path(id, &key);
        if !state.contains(&path) {
            state.set_value(&path, Value::Bool(true))?;
        }
    }
    activity.insert("day".into(), Value::from(day));
    activity.insert("canRaffle".into(), Value::Bool(true));
    activity.insert("result".into(), Value::Null);
    write_activity(state, KIND, id, activity.clone())?;
    Ok(activity)
}

fn today(basic: Record<'_>, now: i64) -> Option<i64> {
    let start = basic.i64("StartTime").filter(|start| *start > 0)?;
    let end = basic.i64("EndTime")?;
    (start..=end)
        .contains(&now)
        .then(|| game_day_key(now) - game_day_key(start))
}

fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    package
        .record(TABLE, "BasicInfo", id)
        .filter(|row| row.str("Id") == Some(id) && activity_row_type(package, *row) == Some(KIND))
}

fn active(package: &Package, now: i64) -> impl Iterator<Item = (&str, i64, Record<'_>)> {
    let entries = package
        .root_record(TABLE, ROOT_CLASS)
        .and_then(|root| root.table("Activity")?.list("FloatParadeData"));
    (0..entries.map_or(0, |entries| entries.len())).filter_map(move |index| {
        let entry = entries?.table(index)?;
        let id = entry.str("Key")?;
        let day = today(basic(package, id)?, now)?;
        Some((id, day, entry.table("Value")?))
    })
}

pub fn has_active(package: &Package, now: i64) -> bool {
    active(package, now).next().is_some()
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for (id, day, content) in active(package, now) {
        schedule(content, id, day)?;
        advance_day(state, id, day)?;
    }
    Ok(())
}

fn draw_reward<'a>(
    package: &Package,
    content: Record<'a>,
    group: &str,
    tactic: Record<'_>,
    mut seed: u64,
) -> Result<(&'a str, RewardBundle), RuleError> {
    let pool = dict_entry(content, "RewardPools", group)
        .and_then(|entry| entry.list("Value"))
        .filter(|pool| !pool.is_empty())
        .ok_or_else(|| RuleError::internal("洽谈会签约奖励池缺失"))?;
    let mut outcomes = BTreeMap::new();
    for index in 0..pool.len() {
        let Some((event_id, reward)) = pool
            .table(index)
            .and_then(|row| Some((row.str("Key")?, row.table("Value")?.table("Reward")?)))
        else {
            return Err(RuleError::internal("洽谈会签约奖励池条目无效"));
        };
        // 客户端只提供变化量。等基础权重与两期公开的策略收益相符。
        let weight = 1.0
            + dict_entry(tactic, "RewardVar", event_id)
                .and_then(|row| row.f32("Value"))
                .map_or(0.0, f64::from);
        if !weight.is_finite()
            || weight <= 0.0
            || outcomes.insert(event_id, (weight, reward)).is_some()
        {
            return Err(RuleError::internal("洽谈会签约奖励权重无效"));
        }
    }
    let total = outcomes.values().map(|(weight, _)| weight).sum::<f64>();
    let roll = next_f64(&mut seed) * total;
    let mut cumulative = 0.0;
    for (event_id, (weight, reward)) in outcomes {
        cumulative += weight;
        if roll < cumulative {
            return Ok((event_id, reward_from_record(package, reward)?));
        }
    }
    Err(RuleError::internal("洽谈会签约奖励池无法抽取"))
}

fn sponsorship(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    day: i64,
    content: Record<'_>,
    daily: Record<'_>,
    group: &str,
) -> Result<Vec<RewardBundle>, RuleError> {
    let group = dict_value(content, "GroupInfos", group)
        .ok_or_else(|| RuleError::internal("洽谈会缺少行业配置"))?;
    if group.i64("ExtRewardDay") != Some(day + 1) {
        return Ok(Vec::new());
    }
    let first = group
        .i64("StartDay")
        .filter(|first| (1..=day + 1).contains(first))
        .ok_or_else(|| RuleError::internal("洽谈会行业起始日无效"))?
        - 1;
    if !(first..day).all(|prior| state.contains(&day_path(id, &prior.to_string()))) {
        return Ok(Vec::new());
    }
    let reward = daily
        .table("ExtReward")
        .ok_or_else(|| RuleError::internal("洽谈会缺少行业赞助奖励"))?;
    Ok(vec![reward_from_record(package, reward)?])
}

pub(super) fn raffle(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
    strategy: i64,
    seed: u64,
) -> Result<Map<String, Value>, RuleError> {
    let basic = basic(package, id).ok_or_else(|| RuleError::bad_request("未知产业合作洽谈会"))?;
    let day = today(basic, now).ok_or_else(|| RuleError::bad_request("产业合作洽谈会当前未开放"))?;
    let content = detail(package, "FloatParadeData", id)
        .ok_or_else(|| RuleError::internal(format!("洽谈会 {id} 缺少活动配置")))?;
    let daily = schedule(content, id, day)?;
    let tactics = content
        .list("TacticList")
        .ok_or_else(|| RuleError::internal("洽谈会缺少谈判策略配置"))?;
    let tactic = (0..tactics.len())
        .filter_map(|index| tactics.table(index))
        .find(|row| row.i64("Id") == Some(strategy))
        .ok_or_else(|| RuleError::bad_request("未知谈判策略"))?;
    let mut activity = advance_day(state, id, day)?;
    let day_key = day.to_string();
    let receipt_path = day_path(id, &day_key);
    if signed_day(&activity) == Some(day) {
        if activity["result"]["strategy"].as_i64() == Some(strategy) {
            if let Some(Value::Object(receipt)) = state.get(&receipt_path) {
                return Ok(receipt);
            }
        }
        return Err(RuleError::bad_request("今日已完成洽谈"));
    }
    if activity["day"].as_i64() != Some(day)
        || activity["canRaffle"].as_bool() != Some(true)
        || state.contains(&receipt_path)
    {
        return Err(RuleError::bad_request("当前无法洽谈"));
    }
    let group = daily
        .str("EventGroupId")
        .ok_or_else(|| RuleError::internal("洽谈会当日日程缺少行业"))?;
    let (event_id, reward) = draw_reward(package, content, group, tactic, seed)?;
    let extra = sponsorship(state, package, id, day, content, daily, group)?;
    let awards = grant_activity_rewards(state, package, now, id, &[reward], None)?;
    let zone_awards = grant_activity_rewards(state, package, now, id, &extra, None)?;
    let receipt = Map::from_iter([
        ("awards".into(), granted_json(&awards)),
        ("zoneAwards".into(), granted_json(&zone_awards)),
    ]);
    activity.insert("day".into(), Value::from(day + 1));
    activity.insert("canRaffle".into(), Value::Bool(false));
    activity.insert(
        "result".into(),
        json!({"strategy": strategy, "eventId": event_id}),
    );
    write_activity(state, KIND, id, activity)?;
    state.set_value(&receipt_path, Value::Object(receipt.clone()))?;
    Ok(receipt)
}
