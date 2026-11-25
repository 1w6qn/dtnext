//! 开服签到（/activity/getChainLogInReward 等 3 个端点）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/activities/checkin/openServer.ts，
//! 数据全部来自官方内容包 open_server_table（根类 clz_Torappu_OpenServerSchedule）：
//!
//! - Schedule: [{Id, VersionId, StartTs, EndTs}]，按 now 落在 [StartTs, EndTs] 选出生效时段；
//! - DataMap[schedule.Id]: {ChainLoginData[0..6], CheckInData[0..13]}，
//!   每档 {Order, ColorId, Item{ItemId, ItemType, Count, Name}}；
//! - 存档 openServer.{chainLogin, checkIn, fullOpen}：
//!   chainLogin {isAvailable, nowIndex, history[7]}、checkIn {isAvailable, history[14]}，
//!   history[i] == 1 表示「该档已达成、未领取」，领取后置 0。
//!
//! 参考实现靠事件总线的 refresh:daily 在登录时推进；本实现把惰性刷新放在 syncData 的
//! 会话刷新流程中，领奖入口只做同一规则的幂等校验。刷新日锚存于隐藏分区 dnExt：
//! - 活动生效且首次访问：初始化结构，连签推进一天（history 追加 1）、累计签到追加一天；
//! - 跨天（day key 变大）：连签若间隔 >1 天则重新计算（nowIndex=-1、history=[]）再推进一天；
//!   累计签到只追加一天（与参考实现每个登录日一次刷新一致）；
//! - 活动不在生效窗口：isAvailable=false，不推进进度。
//!
//! 与参考实现的偏离：参考实现把 reward 返回成数组，而客户端 GetChainLogInRewardResponse.reward
//! 是单条 ActivityItemModel（type/id/count），本实现按客户端契约回单条对象（不可领取时 null）；
//! 终奖 rewards 回数组。活动 V3（长签/里程碑/礼包）不属于这 3 个端点，未实现。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::ext::{ext_get, ext_set};
use crate::grant::{grant_rewards, item_type_name, RewardBundle};
use crate::{GrantedItem, RuleError};

/// open_server_table 根类（FlatBuffers 根记录）。
pub const OPEN_SERVER_TABLE: &str = "open_server_table";
pub const OPEN_SERVER_ROOT_CLASS: &str = "clz_Torappu_OpenServerSchedule";
/// 时段表与数据字典字段。
pub const SCHEDULE_FIELD: &str = "Schedule";
pub const DATA_MAP_FIELD: &str = "DataMap";
pub const CHAIN_LOGIN_CONTAINER: &str = "ChainLoginData";
pub const CHECKIN_CONTAINER: &str = "CheckInData";
/// 物品类型枚举。
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 每日刷新边界（官方 04:00 UTC+8 → now + 4h 的 UTC 日界），与 checkin.rs 同口径。
pub const DAILY_REFRESH_OFFSET_SECS: i64 = 4 * 3600;
/// 连签天数（ChainLoginData 0..6，第 7 档下标 6 为终奖）。
pub const CHAIN_DAYS: usize = 7;
/// 累计签到档位（CheckInData 0..13）。
pub const CHECKIN_DAYS: usize = 14;
/// 连签终奖下标。
pub const CHAIN_FINAL_INDEX: usize = 6;

/// 当前时间对应的 day key（04:00 UTC+8 边界）。
pub fn day_key(now: i64) -> i64 {
    (now + DAILY_REFRESH_OFFSET_SECS).div_euclid(86400)
}

/// 当前生效时段 id（StartTs <= now <= EndTs），无匹配返回 None。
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

/// 某个时段的数据记录（DataMap[scheduleId]）。
fn data_record<'a>(package: &'a Package, schedule_id: &str) -> Option<Record<'a>> {
    package.record(OPEN_SERVER_TABLE, DATA_MAP_FIELD, schedule_id)
}

/// 从数据容器的第 index 档读出一条奖励。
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

/// 存档 openServer 分区（缺省视为空对象）。
fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["openServer"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// 整体写回 openServer 分区（子对象里含数组，状态层会落成 Raw 叶子，只能整体读改写）。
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

fn bool_of(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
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
            *slot = Value::from(1);
        }
    }
    array
}

/// 连签推进一步（history 稠密追加 1；已达 7 天不再推进）。
fn advance_chain_login(chain: &mut Map<String, Value>, gap_days: i64) {
    let has_history = chain.get("history").map(Value::is_array).unwrap_or(false);
    if gap_days > 1 || !has_history {
        chain.insert("nowIndex".to_string(), Value::from(-1));
        chain.insert("history".to_string(), Value::Array(Vec::new()));
    }
    let length = {
        let history = history_mut(chain, "history");
        if history.len() >= CHAIN_DAYS {
            return;
        }
        history.push(Value::from(1));
        history.len()
    };
    chain.insert("nowIndex".to_string(), Value::from(length as i64 - 1));
}

/// 累计签到推进一步（history 稠密追加 1；已达 14 天不再推进）。
fn advance_checkin(check_in: &mut Map<String, Value>) {
    let history = history_mut(check_in, "history");
    if history.len() < CHECKIN_DAYS {
        history.push(Value::from(1));
    }
}

/// 兜底初始化 + 惰性每日推进；返回活动是否生效（状态一律由调用方写回）。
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
        if !chain.contains_key("history") {
            chain.insert("history".to_string(), Value::Array(Vec::new()));
        }
        if !chain.contains_key("nowIndex") {
            chain.insert("nowIndex".to_string(), Value::from(-1));
        }
        if bool_of(chain, "isAvailable") != active {
            chain.insert("isAvailable".to_string(), Value::Bool(active));
        }
    }
    {
        let check_in = object_mut(map, "checkIn");
        if !check_in.contains_key("history") {
            check_in.insert("history".to_string(), Value::Array(Vec::new()));
        }
        if bool_of(check_in, "isAvailable") != active {
            check_in.insert("isAvailable".to_string(), Value::Bool(active));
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

    if !active {
        return Ok(false);
    }

    let day = day_key(now);
    // 每日刷新标记是服务端私有状态：落 dnExt.openServer.refreshDay（不下发客户端）。
    let stored = ext_get(state, &["openServer", "refreshDay"]).and_then(|value| value.as_i64());
    match stored {
        None => {
            ext_set(state, &["openServer", "refreshDay"], Value::from(day))?;
            advance_chain_login(object_mut(map, "chainLogin"), 0);
            advance_checkin(object_mut(map, "checkIn"));
        }
        Some(previous) if day > previous => {
            ext_set(state, &["openServer", "refreshDay"], Value::from(day))?;
            advance_chain_login(object_mut(map, "chainLogin"), day - previous);
            advance_checkin(object_mut(map, "checkIn"));
        }
        Some(_) => {}
    }
    Ok(true)
}

/// 登录同步时惰性推进开服连签与累计签到。04:00 游戏日锚保证同日幂等。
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
    object.get("history")?.as_array()?.get(index)?.as_i64()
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

/// 读档 → 惰性刷新 → 找档位奖励；返回 (map, active, reward)。
fn prepare(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    container: &str,
    index: usize,
) -> Result<(Map<String, Value>, bool, Option<GrantedItem>), RuleError> {
    let mut prepared = state.fork();
    let mut map = read_partition(&mut prepared);
    let active = ensure_daily(&mut prepared, &mut map, package, now)?;
    let reward = if active {
        active_schedule_id(package, now)
            .and_then(|id| data_record(package, &id))
            .and_then(|record| reward_at(package, &record, container, index))
    } else {
        None
    };
    write_partition(&mut prepared, &map)?;
    *state = prepared;
    Ok((map, active, reward))
}

/// 领取连签第 index 天奖励；不可领取返回 None（活动未生效 / 未达成 / 已领取 / 未知档位）。
pub fn chain_login_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> Result<Option<GrantedItem>, RuleError> {
    if index < 0 {
        return Ok(None);
    }
    let (mut map, _active, reward) =
        prepare(state, package, now, CHAIN_LOGIN_CONTAINER, index as usize)?;
    let Some(reward) = reward else {
        write_partition(state, &map)?;
        return Ok(None);
    };
    if history_slot(&map, "chainLogin", index as usize) != Some(1) {
        write_partition(state, &map)?;
        return Ok(None);
    }
    clear_history_slot(&mut map, "chainLogin", index as usize);
    grant_rewards(state, Some(package), now, &[reward_bundle(&reward)])?;
    write_partition(state, &map)?;
    Ok(Some(reward))
}

/// 领取连签终奖（第 7 天）。
pub fn chain_login_final_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let (mut map, _active, reward) = prepare(
        state,
        package,
        now,
        CHAIN_LOGIN_CONTAINER,
        CHAIN_FINAL_INDEX,
    )?;
    let Some(reward) = reward else {
        write_partition(state, &map)?;
        return Ok(Vec::new());
    };
    if history_slot(&map, "chainLogin", CHAIN_FINAL_INDEX) != Some(1) {
        write_partition(state, &map)?;
        return Ok(Vec::new());
    }
    clear_history_slot(&mut map, "chainLogin", CHAIN_FINAL_INDEX);
    grant_rewards(state, Some(package), now, &[reward_bundle(&reward)])?;
    write_partition(state, &map)?;
    Ok(vec![reward])
}

/// 领取累计签到第 index 档奖励。
pub fn open_server_checkin_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> Result<Option<GrantedItem>, RuleError> {
    if index < 0 {
        return Ok(None);
    }
    let (mut map, _active, reward) =
        prepare(state, package, now, CHECKIN_CONTAINER, index as usize)?;
    let Some(reward) = reward else {
        write_partition(state, &map)?;
        return Ok(None);
    };
    if history_slot(&map, "checkIn", index as usize) != Some(1) {
        write_partition(state, &map)?;
        return Ok(None);
    }
    clear_history_slot(&mut map, "checkIn", index as usize);
    {
        let check_in = object_mut(&mut map, "checkIn");
        let history = history_mut(check_in, "history");
        let exhausted =
            history.len() >= CHECKIN_DAYS && history.iter().all(|slot| slot.as_i64() == Some(0));
        if exhausted {
            let check_in = object_mut(&mut map, "checkIn");
            check_in.insert("isAvailable".to_string(), Value::Bool(false));
        }
    }
    grant_rewards(state, Some(package), now, &[reward_bundle(&reward)])?;
    write_partition(state, &map)?;
    Ok(Some(reward))
}
