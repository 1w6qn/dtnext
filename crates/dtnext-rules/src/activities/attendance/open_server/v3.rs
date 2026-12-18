use std::sync::Arc;

use dtnext_data::{Package, Record};
pub(crate) use dtnext_rules_core::backflow::open_server::lookup;
use dtnext_rules_core::backflow::open_server::{force_open_at, force_open_periods};
use dtnext_rules_core::item::pack_rewards;
use dtnext_rules_core::reward::{GrantOutcome, RewardBundle};
use dtnext_rules_core::mission::MISSION_STATE_CLAIMED;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE};
use crate::reset::{game_day_key, game_day_start_from_key, weekday_from_game_day};
use crate::RuleError;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::activities::shared::rewards::ActivityRewards;
use crate::rewards::RewardGrants;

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
const WEEKLY_TYPE: &str = "enum__Torappu_WeeklyType";

/// The resource entitlement starts independently of the welcome missions panel.
struct ResourceRules {
    unlock_stage: String,
    duration: i64,
    force_open: Vec<(i64, i64)>,
}

impl ResourceRules {
    fn load(package: &Package) -> Arc<Option<Self>> {
        package.cached_projection(|| {
            let table = package.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?;
            table.table("OpenServerV3Data")?;
            let constants = table.table("Constant")?;
            let unlock_stage = constants.str("ResFullOpenUnlockStageId")?;
            package.record("stage_table", "Stages", unlock_stage)?;
            let duration = constants.i64("ResFullOpenDuration").filter(|days| *days > 0)?;
            Some(Self {
                unlock_stage: unlock_stage.to_owned(),
                duration,
                force_open: force_open_periods(package, None),
            })
        })
    }

    fn eligible(&self, state: &mut PlayerState, now: i64) -> bool {
        now >= START_TS
            && passed(state, &self.unlock_stage)
            && ext_get_i64(state, FULL_OPEN_DAY).is_none_or(|prev| prev <= game_day_key(now))
    }
}

/// 已加载包提供的新号资源参数；不表示某个玩家已达开放条件。
pub fn diagnostic_resource_config(package: &Package) -> Option<(String, i64)> {
    let rules = ResourceRules::load(package);
    let rules = rules.as_ref().as_ref()?;
    Some((rules.unlock_stage.clone(), rules.duration))
}

fn passed(state: &mut PlayerState, stage_id: &str) -> bool {
    state.get_i64(&["dungeon", "stages", stage_id, "state"]).unwrap_or(0) >= 2
}

fn weekly_type<'a>(package: &'a Package, row: Record<'_>) -> Option<&'a str> {
    package.enum_name(WEEKLY_TYPE, row.i64("Type")?)
}

fn config(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?
        .table("OpenServerV3Data")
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
        || !passed(state, UNLOCK_STAGE)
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

fn full_open_remaining(
    state: &mut PlayerState,
    duration: i64,
    day: i64,
    force_open: &[(i64, i64)],
) -> Option<i64> {
    let (remaining, from) = match (state.get_i64(FULL_OPEN_REMAIN), ext_get_i64(state, FULL_OPEN_DAY)) {
        (Some(saved), from) => (saved.max(0), from.unwrap_or(day)),
        _ => {
            // 旧角色有实际开通时间才可迁移，不能把导入的通关状态当作今天首次开通。
            let start = state.get_i64(&["openServer", "fullOpen", "startTs"]).filter(|ts| *ts > 0)?;
            (duration, game_day_key(start))
        }
    };
    (from <= day).then(|| remaining_days(remaining, from, day, force_open))
}

fn remaining_days(mut remaining: i64, from: i64, day: i64, force_open: &[(i64, i64)]) -> i64 {
    // 按 04:00 游戏日结转；常规轮换开放不暂停新人窗口。
    for elapsed in from..day {
        if remaining == 0 {
            break;
        }
        if !force_open_at(force_open, game_day_start_from_key(elapsed)) {
            remaining -= 1;
        }
    }
    remaining
}

fn refresh_full_open(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let rules = ResourceRules::load(package);
    let Some(rules) = rules.as_ref().as_ref().filter(|rules| rules.eligible(state, now)) else {
        return Ok(());
    };
    if state.get_i64(FULL_OPEN_REMAIN) == Some(0) && ext_get_i64(state, FULL_OPEN_DAY).is_some() {
        return Ok(());
    }
    let day = game_day_key(now);
    if let Some(remain) = full_open_remaining(state, rules.duration, day, &rules.force_open) {
        let today = remain > 0 && !force_open_at(&rules.force_open, now);
        state.set_value(FULL_OPEN, json!({ "today": today, "remain": remain }))?;
        ext_set_i64(state, FULL_OPEN_DAY, day)?;
    }
    Ok(())
}

/// The first real completion starts the clock inside the battle's candidate state.
pub(crate) fn on_resource_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let rules = ResourceRules::load(package);
    let Some(rules) = rules.as_ref().as_ref() else { return Ok(()); };
    if stage_id != rules.unlock_stage
        || !rules.eligible(state, now)
        || state.get_i64(FULL_OPEN_REMAIN).is_some()
        || ext_get_i64(state, FULL_OPEN_DAY).is_some()
    {
        return Ok(());
    }
    // Imported legacy entitlements (including those that already expired) are not new claims.
    if state.get_i64(&["openServer", "fullOpen", "startTs"]).is_some_and(|ts| ts > 0)
        || state.get(&["openServer", "checkIn", "history"])
            .as_ref().and_then(Value::as_array).is_some_and(|history| !history.is_empty())
    {
        return refresh_full_open(state, package, now);
    }
    let today = !force_open_at(&rules.force_open, now);
    state.set_value(FULL_OPEN, json!({ "today": today, "remain": rules.duration }))?;
    ext_set_i64(state, FULL_OPEN_DAY, game_day_key(now))?;
    Ok(())
}

pub(crate) fn resource_zone_available(
    state: &mut PlayerState,
    package: &Package,
    zone: &str,
    now: i64,
) -> bool {
    let Some(zone_row) = package.record("zone_table", "WeeklyAdditionInfo", zone) else {
        return true;
    };
    let rules = ResourceRules::load(package);
    let zone_type = weekly_type(package, zone_row);
    if now >= START_TS && config(package).is_some()
        && state.get_i64(&["status", "registerTs"]).is_some_and(|ts| ts >= START_TS)
    {
        // 常规轮换和公共全开不应跳过新角色本身的开放条件。
        // 老角色及导入档的普通/回归资格沿用原逻辑。
        match zone_type {
            Some("MATERIAL" | "SPECIAL") if !rules.as_ref().as_ref()
                .is_some_and(|rules| passed(state, &rules.unlock_stage)) => return false,
            Some("EVOLVE") if !passed(state, UNLOCK_STAGE) => return false,
            _ => {}
        }
    }
    let Some(days) = zone_row.list("DaysOfWeek") else {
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
        && rules.as_ref().as_ref().is_some_and(|rules| {
            rules.eligible(state, now)
                && (match zone_type {
                    Some("MATERIAL" | "SPECIAL") => true,
                    Some("EVOLVE") => passed(state, UNLOCK_STAGE),
                    _ => false,
                })
                && full_open_remaining(state, rules.duration, day, &rules.force_open)
                    .is_some_and(|remain| remain > 0)
        })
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
    let data = available_data(state, package, now);
    if data.is_none()
        && !ResourceRules::load(package)
            .as_ref().as_ref().is_some_and(|rules| rules.eligible(state, now))
    {
        return Ok(());
    }
    let mut prepared = state.fork();
    if let Some(data) = data {
        refresh(&mut prepared, package, now, data)?;
    } else {
        refresh_full_open(&mut prepared, package, now)?;
    }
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
            let packs = pack_rewards(package, &reward.id, reward.count);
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
        if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            let items = state.grant_activity_rewards(
                package,
                now,
                "openServerV3",
                batch,
                None,
            )?;
            result.reward_items.extend(items.iter().map(|item| {
                json!({ "id": item.id, "count": item.count, "type": item.ty, "charGet": null })
            }));
            dtnext_rules_core::reward::merge_items(&mut result.items, items);
        } else {
            let outcome = state.grant_rewards_with_chars(package, now, batch)?;
            result.reward_items.extend(outcome.reward_items);
            dtnext_rules_core::reward::merge_items(&mut result.items, outcome.items);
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

#[cfg(test)]
mod resource_tests {
    use super::*;

    #[test]
    fn resource_window_starts_full_and_expires_after_fourteen_game_days() {
        let day = 20_000;
        assert_eq!(remaining_days(14, day, day, &[]), 14);
        assert_eq!(remaining_days(14, day, day + 13, &[]), 1);
        assert_eq!(remaining_days(14, day, day + 14, &[]), 0);
        assert_eq!(remaining_days(14, day, day + 100, &[]), 0);
    }

    #[test]
    fn global_force_open_pauses_only_the_covered_game_day_boundaries() {
        let day = 20_000;
        let second_day = game_day_start_from_key(day + 1);
        let fourth_day = game_day_start_from_key(day + 3);
        let period = [(second_day, fourth_day - 1)];
        assert_eq!(remaining_days(14, day, day + 3, &period), 13);
        assert_eq!(remaining_days(14, day, day + 4, &period), 12);
        assert_eq!(remaining_days(14, day, day + 16, &period), 0);
    }
}
