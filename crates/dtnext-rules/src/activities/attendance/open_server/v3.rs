use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE};
use crate::reset::{game_day_key, game_day_start_from_key, weekday_from_game_day};
use crate::RuleError;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::{GrantOutcome, RewardBundle, grant_rewards_with_chars};
use crate::mission::MISSION_STATE_CLAIMED;

// 「时间啊，向前！」版本中的新人欢迎系统于 2026-11-01 12:00（UTC+8）升级。
const START_TS: i64 = 1_793_505_600;
pub(crate) const UNLOCK_STAGE: &str = "main_01-10";
const REFRESH_DAY: &[&str] = &["openServerV3", "refreshDay"];
const FULL_OPEN_DAY: &[&str] = &["openServerV3", "fullOpenDay"];
const CHECK_IN: &[&str] = &["openServerV3", "checkIn"];
const CHECK_IN_GROUP: &[&str] = &["openServerV3", "checkIn", "groupId"];
const CHECK_IN_HISTORY: &[&str] = &["openServerV3", "checkIn", "history"];
const MILESTONE: &[&str] = &["openServerV3", "mission", "milestone"];
const MILESTONE_GROUP: &[&str] = &["openServerV3", "mission", "milestone", "groupId"];
pub(crate) const MILESTONE_POINTS: &[&str] = &["openServerV3", "mission", "milestone", "point"];
pub(crate) const POINT_ITEM: &str = "openserver3_point_token";
const MILESTONE_CLAIMED: &[&str] = &["openServerV3", "mission", "milestone", "got"];
const FULL_OPEN: &[&str] = &["openServerV3", "fullOpen"];
const FULL_OPEN_REMAIN: &[&str] = &["openServerV3", "fullOpen", "remain"];

fn config(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?
        .table("OpenServerV3Data")
}

pub(crate) fn lookup<'a>(data: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let entries = data.list(field)?;
    (0..entries.len())
        .filter_map(|index| entries.table(index))
        .find(|entry| entry.str("Key") == Some(key))?
        .table("Value")
}

fn registered_before_upgrade(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["status", "registerTs"])
        .is_some_and(|ts| ts > 0 && ts < START_TS)
}

pub(crate) fn available_data<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
) -> Option<Record<'a>> {
    if now < START_TS
        || state
            .get_i64(&["dungeon", "stages", UNLOCK_STAGE, "state"])
            .unwrap_or(0)
            < 2
        || ext_get_i64(state, REFRESH_DAY).is_some_and(|previous| previous > game_day_key(now))
    {
        return None;
    }
    config(package)
}

fn initialize(state: &mut PlayerState, data: Record<'_>) -> Result<(), RuleError> {
    let old_player = registered_before_upgrade(state);
    let (check_in_id, milestone_id) = if old_player {
        ("new_login_g_1", "new_bp_g_1")
    } else {
        ("new_login_g_2", "new_bp_g_2")
    };
    let check_in_unset = state
        .get(CHECK_IN_GROUP)
        .as_ref()
        .and_then(Value::as_str)
        .is_none_or(str::is_empty);
    if check_in_unset && lookup(data, "CheckInData", check_in_id).is_some() {
        let history = if old_player {
            state
                .get(&["openServer", "checkIn", "history"])
                .and_then(|value| {
                    value.as_array().map(|slots| {
                        Value::Array(
                            slots
                                .iter()
                                .map(|slot| Value::from(super::slot_value(slot)))
                                .collect(),
                        )
                    })
                })
                .unwrap_or_else(|| json!([]))
        } else {
            json!([])
        };
        state.set_value(
            CHECK_IN,
            json!({ "groupId": check_in_id, "history": history }),
        )?;
    }
    let milestone_unset = state
        .get(MILESTONE_GROUP)
        .as_ref()
        .and_then(Value::as_str)
        .is_none_or(str::is_empty);
    if milestone_unset && lookup(data, "MilestoneGroupData", milestone_id).is_some() {
        state.set_value(
            MILESTONE,
            json!({ "groupId": milestone_id, "point": 0, "got": [] }),
        )?;
    }
    Ok(())
}

fn refresh_milestone(state: &mut PlayerState, data: Record<'_>) -> Result<(), RuleError> {
    let Some(point) = state.get_i64(MILESTONE_POINTS) else {
        return Ok(());
    };
    if !state.contains(&["mission", "missions", "GUIDE_V3"]) {
        return Ok(());
    }
    let Some(missions) = data.list("MissionData") else {
        return Ok(());
    };
    let mut total = 0i64;
    for definition in (0..missions.len())
        .filter_map(|index| missions.table(index))
        .filter_map(|entry| entry.table("Value"))
    {
        let Some(id) = definition.str("Id") else {
            continue;
        };
        if state.get_i64(&["mission", "missions", "GUIDE_V3", id, "state"])
            != Some(MISSION_STATE_CLAIMED)
        {
            continue;
        }
        if let Some(rewards) = definition.list("Rewards") {
            for reward in (0..rewards.len()).filter_map(|index| rewards.table(index)) {
                if reward.str("Id") == Some(POINT_ITEM) {
                    total = total.saturating_add(reward.i64("Count").unwrap_or(0).max(0));
                }
            }
        }
    }
    if total > point {
        state.set_i64(MILESTONE_POINTS, total)?;
    }
    Ok(())
}

pub(crate) fn force_open_periods(package: &Package, zone: Option<&str>) -> Vec<(i64, i64)> {
    let zones = zone.map(|zone| vec![zone.to_string()]).unwrap_or_else(|| {
        package
            .keys("zone_table", "WeeklyAdditionInfo")
            .unwrap_or_default()
    });
    if zones.is_empty() {
        return Vec::new();
    }
    package
        .keys("stage_table", "ForceOpenTable")
        .unwrap_or_default()
        .iter()
        .filter_map(|id| {
            let period = package.record("stage_table", "ForceOpenTable", id)?;
            let open_zones = period.list("ForceOpenList")?;
            if !zones
                .iter()
                .all(|zone| (0..open_zones.len()).any(|index| open_zones.str(index) == Some(zone)))
            {
                return None;
            }
            Some((period.i64("StartTime")?, period.i64("EndTime")?))
        })
        .collect()
}

pub(crate) fn force_open_at(periods: &[(i64, i64)], now: i64) -> bool {
    periods
        .iter()
        .any(|&(start, end)| start <= now && now <= end)
}

fn full_open_remaining(
    state: &mut PlayerState,
    package: &Package,
    day: i64,
    force_open: &[(i64, i64)],
) -> Option<i64> {
    let duration = package
        .root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)
        .and_then(|table| table.table("Constant"))
        .and_then(|constant| constant.i64("ResFullOpenDuration"))
        .filter(|duration| *duration > 0)?;
    let mut remaining = if let Some(saved) = state.get_i64(FULL_OPEN_REMAIN) {
        saved.clamp(0, duration)
    } else if let Some(start) = state
        .get_i64(&["openServer", "fullOpen", "startTs"])
        .filter(|ts| *ts > 0)
    {
        game_day_key(start)
            .saturating_add(duration)
            .saturating_sub(day)
            .clamp(0, duration)
    } else if state
        .get(&["openServer", "checkIn", "history"])
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|history| !history.is_empty())
    {
        0
    } else {
        duration
    };
    // 内容排期全开时保留新人资源关的当日次数，仍按 04:00 记录游戏日。
    let previous = ext_get_i64(state, FULL_OPEN_DAY).unwrap_or(day);
    for elapsed in previous..day {
        if remaining == 0 {
            break;
        }
        let start = game_day_start_from_key(elapsed);
        if !force_open_at(force_open, start) {
            remaining -= 1;
        }
    }
    Some(remaining)
}

fn refresh_full_open(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if state.get_i64(FULL_OPEN_REMAIN) == Some(0) && ext_get_i64(state, FULL_OPEN_DAY).is_some() {
        return Ok(());
    }
    let day = game_day_key(now);
    let periods = force_open_periods(package, None);
    if let Some(remain) = full_open_remaining(state, package, day, &periods) {
        let today = remain > 0 && !force_open_at(&periods, now);
        state.set_value(FULL_OPEN, json!({ "today": today, "remain": remain }))?;
        ext_set_i64(state, FULL_OPEN_DAY, day)?;
    }
    Ok(())
}

pub(crate) fn resource_zone_available(
    state: &mut PlayerState,
    package: &Package,
    zone: &str,
    now: i64,
) -> bool {
    let Some(config) = package.record("zone_table", "WeeklyAdditionInfo", zone) else {
        return true;
    };
    let Some(days) = config.list("DaysOfWeek") else {
        return true;
    };
    let day = game_day_key(now);
    let weekday = weekday_from_game_day(day);
    if (0..days.len()).any(|index| days.i64(index) == Some(weekday))
        || force_open_at(&force_open_periods(package, Some(zone)), now)
    {
        return true;
    }
    if state.get_i64(FULL_OPEN_REMAIN) != Some(0)
        && available_data(state, package, now).is_some()
        && full_open_remaining(state, package, day, &force_open_periods(package, None))
            .is_some_and(|remain| remain > 0)
    {
        return true;
    }
    if crate::backflow::resource_open(state, package, now) {
        return true;
    }
    ["openServer", "playerReturn"].iter().any(|system| {
        state
            .get(&[system, "fullOpen", "today"])
            .as_ref()
            .is_some_and(|today| super::slot_value(today) == 1)
            && state
                .get_i64(&["status", "lastRefreshTs"])
                .is_some_and(|last| last > 0 && game_day_key(last) == day)
    })
}

fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    data: Record<'_>,
) -> Result<(), RuleError> {
    let day = game_day_key(now);
    let previous = ext_get_i64(state, REFRESH_DAY);
    initialize(state, data)?;
    if previous != Some(day) {
        let group_id = state.get(CHECK_IN_GROUP);
        let mut history = state
            .get(CHECK_IN_HISTORY)
            .and_then(|value| match value {
                Value::Array(history) => Some(history),
                _ => None,
            })
            .unwrap_or_default();
        let len = group_id
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|id| lookup(data, "CheckInData", id))
            .and_then(|group| group.list("CheckInItemList"))
            .map_or(0, |items| items.len());
        if history.len() < len {
            history.push(Value::from(1));
            state.set_value(CHECK_IN_HISTORY, Value::Array(history))?;
        }
        ext_set_i64(state, REFRESH_DAY, day)?;
    }
    refresh_full_open(state, package, now)?;
    refresh_milestone(state, data)
}

pub fn refresh_daily(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(data) = available_data(state, package, now) else {
        return Ok(());
    };
    let mut prepared = state.fork();
    refresh(&mut prepared, package, now, data)?;
    *state = prepared;
    Ok(())
}

pub(crate) fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: Vec<RewardBundle>,
) -> Result<GrantOutcome, RuleError> {
    let mut contents = Vec::new();
    for reward in rewards {
        if reward.id.is_empty() || reward.count <= 0 {
            return Err(RuleError::internal("新人欢迎奖励配置无效"));
        }
        if reward.item_type == "ITEM_PACK" {
            let packs = crate::item::pack_rewards(package, &reward.id, reward.count);
            if packs.is_empty() {
                return Err(RuleError::internal("新人欢迎奖励礼包配置无效"));
            }
            contents.extend(
                packs
                    .into_iter()
                    .map(|item| RewardBundle::new(item.id, item.count, item.ty)),
            );
        } else {
            contents.push(reward);
        }
    }
    let mut result = GrantOutcome::default();
    for reward in &contents {
        let batch = std::slice::from_ref(reward);
        if crate::item::is_consumable_type(&reward.item_type) {
            let items = crate::grant::grant_activity_rewards(
                state,
                package,
                now,
                "openServerV3",
                batch,
                None,
            )?;
            result.reward_items.extend(items.iter().map(|item| {
                json!({ "id": item.id, "count": item.count, "type": item.ty, "charGet": null })
            }));
            crate::grant::merge_items(&mut result.items, items);
        } else {
            let outcome = grant_rewards_with_chars(state, package, now, batch)?;
            result.reward_items.extend(outcome.reward_items);
            crate::grant::merge_items(&mut result.items, outcome.items);
        }
    }
    if result.reward_items.is_empty() {
        return Err(RuleError::internal("新人欢迎奖励未发放"));
    }
    Ok(result)
}

pub fn check_in_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> Result<GrantOutcome, RuleError> {
    let Ok(index) = usize::try_from(index) else {
        return Ok(GrantOutcome::default());
    };
    let Some(data) = available_data(state, package, now) else {
        return Ok(GrantOutcome::default());
    };
    let mut prepared = state.fork();
    refresh(&mut prepared, package, now, data)?;
    let Some(Value::Object(check_in)) = prepared.get(CHECK_IN) else {
        return Ok(GrantOutcome::default());
    };
    let Some(mut history) = check_in.get("history").and_then(Value::as_array).cloned() else {
        return Ok(GrantOutcome::default());
    };
    if history.get(index).map(super::slot_value) != Some(1) {
        return Ok(GrantOutcome::default());
    }
    let rewards = check_in
        .get("groupId")
        .and_then(Value::as_str)
        .and_then(|id| lookup(data, "CheckInData", id))
        .and_then(|group| group.list("CheckInItemList"))
        .and_then(|items| {
            let order = i64::try_from(index).ok()?.checked_add(1)?;
            (0..items.len())
                .filter_map(|index| items.table(index))
                .find(|item| item.i64("Order") == Some(order))
        })
        .and_then(|item| item.list("RewardList"))
        .ok_or_else(|| RuleError::internal("新人签到奖励配置缺失"))?;
    let result = grant(
        &mut prepared,
        package,
        now,
        RewardBundle::from_list(package, rewards),
    )?;
    history[index] = Value::from(0);
    prepared.set_value(CHECK_IN_HISTORY, Value::Array(history))?;
    *state = prepared;
    Ok(result)
}

pub fn milestone_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    levels: &[i64],
) -> Result<GrantOutcome, RuleError> {
    let Some(data) = available_data(state, package, now) else {
        return Ok(GrantOutcome::default());
    };
    let mut prepared = state.fork();
    refresh(&mut prepared, package, now, data)?;
    let Some(Value::Object(milestone)) = prepared.get(MILESTONE) else {
        return Ok(GrantOutcome::default());
    };
    let Some(items) = milestone
        .get("groupId")
        .and_then(Value::as_str)
        .and_then(|id| lookup(data, "MilestoneGroupData", id))
        .and_then(|group| group.list("ItemList"))
    else {
        return Ok(GrantOutcome::default());
    };
    let point = milestone.get("point").and_then(Value::as_i64).unwrap_or(0);
    let mut got = milestone
        .get("got")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut rewards = Vec::new();
    for &level in levels {
        if got.iter().any(|entry| entry.as_i64() == Some(level)) {
            continue;
        }
        let Some(item) = (0..items.len())
            .filter_map(|index| items.table(index))
            .find(|item| {
                item.i64("Level") == Some(level)
                    && item
                        .i64("PointCnt")
                        .is_some_and(|required| point >= required)
            })
        else {
            continue;
        };
        let reward = item
            .table("Reward")
            .ok_or_else(|| RuleError::internal("见习任务里程碑奖励配置缺失"))?;
        rewards.push(RewardBundle::from_record(package, reward));
        got.push(Value::from(level));
    }
    if rewards.is_empty() {
        return Ok(GrantOutcome::default());
    }
    let result = grant(&mut prepared, package, now, rewards)?;
    prepared.set_value(MILESTONE_CLAIMED, Value::Array(got))?;
    *state = prepared;
    Ok(result)
}
