// history 中的 1 表示已达成、未领取。客户端的连签 reward 是单个对象或 null，只有终奖 rewards 是数组。

use dtnext_data::{Package, Record};
use dtnext_rules_core::reward::{item_type_name, RewardBundle};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::rewards::RewardGrants;
use crate::{GrantedItem, RuleError};

pub mod v3;

pub use dtnext_rules_core::backflow::open_server::{OPEN_SERVER_ROOT_CLASS, OPEN_SERVER_TABLE};

pub const SCHEDULE_FIELD: &str = "Schedule";
pub const DATA_MAP_FIELD: &str = "DataMap";
pub const CHAIN_LOGIN_CONTAINER: &str = "ChainLoginData";
pub const CHECKIN_CONTAINER: &str = "CheckInData";
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const CHAIN_DAYS: usize = 7;
pub const CHECKIN_DAYS: usize = 14;
pub const CHAIN_FINAL_INDEX: usize = 6;
const REFRESH_DAY: &[&str] = &["openServer", "refreshDay"];
const CHAIN_CLAIMED: &[&str] = &["openServer", "chainClaimed"];

fn active_schedule_id(package: &Package, now: i64) -> Option<String> {
    let root = package.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?;
    let schedule = root.list(SCHEDULE_FIELD)?;
    for index in 0..schedule.len() {
        let Some(entry) = schedule.table(index) else {
            continue;
        };
        let start = entry.i64("StartTs").unwrap_or(0);
        let end = entry.i64("EndTs").unwrap_or(0);
        if start <= now && now <= end {
            return entry.str("Id").map(str::to_string);
        }
    }
    None
}

fn data_record<'a>(package: &'a Package, schedule_id: &str) -> Option<Record<'a>> {
    package.record(OPEN_SERVER_TABLE, DATA_MAP_FIELD, schedule_id)
}

fn reward_at(
    package: &Package,
    record: &Record<'_>,
    container: &str,
    index: usize,
) -> Option<GrantedItem> {
    let list = record.list(container)?;
    if index >= list.len() {
        return None;
    }
    let entry = list.table(index)?;
    let item = entry.table("Item")?;
    let id = item.str("ItemId")?.to_string();
    if id.is_empty() {
        return None;
    }
    let count = item.i64("Count").unwrap_or(0);
    if count <= 0 {
        return None;
    }
    Some(GrantedItem {
        id,
        count,
        ty: item_type_name(package, item.i64("ItemType").unwrap_or(0)),
    })
}

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["openServer"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

// openServer 包含数组，可能已存为 Raw 叶子，须整体读写。
fn write_partition(state: &mut PlayerState, map: &Map<String, Value>) -> Result<(), RuleError> {
    state.set_value(&["openServer"], Value::Object(map.clone()))?;
    Ok(())
}

fn object_mut<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut().expect("object inserted above")
}

fn slot_value(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_bool().map(i64::from))
        .unwrap_or(0)
}

/// history 数组视图（元素统一成 int，避免客户端反序列化 null）。
fn history_mut<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Vec<Value> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if !entry.is_array() {
        *entry = Value::Array(Vec::new());
    }
    let array = entry.as_array_mut().expect("array inserted above");
    for slot in array.iter_mut() {
        if !slot.is_i64() {
            *slot = Value::from(slot_value(slot));
        }
    }
    array
}

fn advance_chain_login(
    state: &mut PlayerState,
    chain: &mut Map<String, Value>,
    gap_days: i64,
) -> Result<(), RuleError> {
    let length = {
        let history = history_mut(chain, "history");
        if history.len() >= CHAIN_DAYS {
            return Ok(());
        }
        let mut claimed = ext_get_i64(state, CHAIN_CLAIMED).unwrap_or(0);
        if gap_days > 1 {
            // 中断只清空本轮连签天数，已领取的奖励不能在下一轮重复领取。
            for (index, slot) in history.iter().enumerate() {
                if slot_value(slot) == 0 {
                    claimed |= 1 << index;
                }
            }
            ext_set_i64(state, CHAIN_CLAIMED, claimed)?;
            history.clear();
        }
        history.push(Value::from(i64::from(claimed & (1 << history.len()) == 0)));
        history.len()
    };
    chain.insert("nowIndex".to_string(), Value::from(length as i64 - 1));
    Ok(())
}

fn advance_checkin(check_in: &mut Map<String, Value>) {
    let history = history_mut(check_in, "history");
    if history.len() < CHECKIN_DAYS {
        history.push(Value::from(1));
    }
}

fn update_availability(map: &mut Map<String, Value>, key: &str, days: usize, active: bool) {
    let activity = object_mut(map, key);
    let history = history_mut(activity, "history");
    let exhausted = history.len() >= days && history.iter().all(|slot| slot_value(slot) == 0);
    activity.insert("isAvailable".to_string(), Value::Bool(active && !exhausted));
}

fn ensure_daily(
    state: &mut PlayerState,
    map: &mut Map<String, Value>,
    package: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let schedule_id = active_schedule_id(package, now);
    let active = schedule_id.is_some();

    {
        let chain = object_mut(map, "chainLogin");
        if !chain.contains_key("nowIndex") {
            chain.insert("nowIndex".to_string(), Value::from(-1));
        }
    }
    {
        let full = object_mut(map, "fullOpen");
        for (key, value) in [
            ("isAvailable", Value::Bool(false)),
            ("startTs", Value::from(-1)),
            ("today", Value::Bool(false)),
            ("remain", Value::from(0)),
        ] {
            if !full.contains_key(key) {
                full.insert(key.to_string(), value);
            }
        }
    }

    let day = crate::reset::game_day_key(now);
    let stored = ext_get_i64(state, REFRESH_DAY);
    if active && stored.is_none_or(|previous| day > previous) {
        ext_set_i64(state, REFRESH_DAY, day)?;
        advance_chain_login(
            state,
            object_mut(map, "chainLogin"),
            day - stored.unwrap_or(day),
        )?;
        advance_checkin(object_mut(map, "checkIn"));
    }
    update_availability(map, "chainLogin", CHAIN_DAYS, active);
    update_availability(map, "checkIn", CHECKIN_DAYS, active);
    Ok(active && stored.is_none_or(|previous| day >= previous))
}

pub fn refresh_daily(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let mut prepared = state.fork();
    let mut map = read_partition(&mut prepared);
    let active = ensure_daily(&mut prepared, &mut map, package, now)?;
    write_partition(&mut prepared, &map)?;
    let changed = prepared.version() != state.version();
    *state = prepared;
    Ok(active && changed)
}

fn history_slot(map: &Map<String, Value>, key: &str, index: usize) -> Option<i64> {
    let object = map.get(key)?.as_object()?;
    object
        .get("history")?
        .as_array()?
        .get(index)
        .map(slot_value)
}

fn clear_history_slot(map: &mut Map<String, Value>, key: &str, index: usize) {
    let Some(object) = map.get_mut(key).and_then(Value::as_object_mut) else {
        return;
    };
    let history = history_mut(object, "history");
    if index < history.len() {
        history[index] = Value::from(0);
    }
}

fn reward_bundle(item: &GrantedItem) -> RewardBundle {
    RewardBundle::new(item.id.clone(), item.count, item.ty.clone())
}

fn claim_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    container: &str,
    activity: &str,
    days: usize,
    index: usize,
) -> Result<Option<GrantedItem>, RuleError> {
    let mut prepared = state.fork();
    let mut map = read_partition(&mut prepared);
    let active = ensure_daily(&mut prepared, &mut map, package, now)?;
    let reward = if active && history_slot(&map, activity, index) == Some(1) {
        active_schedule_id(package, now)
            .and_then(|id| data_record(package, &id))
            .and_then(|record| reward_at(package, &record, container, index))
    } else {
        None
    };
    if let Some(reward) = &reward {
        let granted = prepared.grant_rewards(package, now, &[reward_bundle(reward)])?;
        if granted.is_empty() {
            return Err(RuleError::internal("开服签到奖励未发放"));
        }
        clear_history_slot(&mut map, activity, index);
        update_availability(&mut map, activity, days, active);
    }
    write_partition(&mut prepared, &map)?;
    *state = prepared;
    Ok(reward)
}

pub fn chain_login_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> Result<Option<GrantedItem>, RuleError> {
    if index < 0 || index >= CHAIN_FINAL_INDEX as i64 {
        return Ok(None);
    }
    claim_reward(
        state,
        package,
        now,
        CHAIN_LOGIN_CONTAINER,
        "chainLogin",
        CHAIN_DAYS,
        index as usize,
    )
}

pub fn chain_login_final_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let reward = claim_reward(
        state,
        package,
        now,
        CHAIN_LOGIN_CONTAINER,
        "chainLogin",
        CHAIN_DAYS,
        CHAIN_FINAL_INDEX,
    )?;
    Ok(reward.into_iter().collect())
}

pub fn open_server_checkin_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> Result<Option<GrantedItem>, RuleError> {
    if index < 0 || index >= CHECKIN_DAYS as i64 {
        return Ok(None);
    }
    claim_reward(
        state,
        package,
        now,
        CHECKIN_CONTAINER,
        "checkIn",
        CHECKIN_DAYS,
        index as usize,
    )
}
