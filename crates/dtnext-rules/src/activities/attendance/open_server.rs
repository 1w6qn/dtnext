// history 中的 1 表示已达成、未领取。客户端的连签 reward 是单个对象或 null，只有终奖 rewards 是数组。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{item_type_name, merge_items, GrantOutcome};
use crate::grant::{grant_activity_rewards, grant_rewards_with_chars, reward_item_without_char};
use crate::ext::{ext_get_i64, ext_set_i64};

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

fn active_schedule_id(package: &Package, now: i64) -> Option<&str> {
    package.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)?
        .records(SCHEDULE_FIELD)
        .find(|row| row.i64_or_zero("StartTs") <= now && now <= row.i64_or_zero("EndTs"))?
        .str("Id")
}

fn reward_at(
    package: &Package,
    record: &Record<'_>,
    container: &str,
    index: usize,
) -> Option<GrantedItem> {
    let item = record.list(container)?.table(index)?.table("Item")?;
    let id = item.nonempty_str("ItemId")?.to_owned();
    let count = item.i64("Count").filter(|&count| count > 0)?;
    Some(GrantedItem {
        id,
        count,
        ty: item_type_name(package, item.i64_or_zero("ItemType")),
    })
}

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["openServer"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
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
) -> RuleResult {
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

fn ensure_daily<'a>(
    state: &mut PlayerState,
    map: &mut Map<String, Value>,
    package: &'a Package,
    now: i64,
) -> RuleResult<Option<&'a str>> {
    let schedule_id = active_schedule_id(package, now);
    let active = schedule_id.is_some();

    object_mut(map, "chainLogin").entry("nowIndex").or_insert(Value::from(-1));
    let full = object_mut(map, "fullOpen");
    full.entry("isAvailable").or_insert(Value::Bool(false));
    full.entry("startTs").or_insert(Value::from(-1));
    full.entry("today").or_insert(Value::Bool(false));
    full.entry("remain").or_insert(Value::from(0));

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
    for track in [CHAIN, CHECK_IN] {
        update_availability(map, track.key, track.days, active);
    }
    Ok(schedule_id.filter(|_| stored.is_none_or(|previous| day >= previous)))
}

// openServer 的历史数组可能仍在 Raw 叶子中，整分区写回，未命中奖励也要提交日刷新。
fn update_daily<T>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    apply: impl FnOnce(&mut PlayerState, &mut Map<String, Value>, &str) -> RuleResult<T>,
) -> RuleResult<Option<T>> {
    state.try_update(|prepared| {
        let mut map = read_partition(prepared);
        let schedule = ensure_daily(prepared, &mut map, package, now)?;
        let result = schedule.map(|id| apply(prepared, &mut map, id)).transpose()?;
        prepared.set_value(&["openServer"], Value::Object(map))?;
        Ok(result)
    })
}

pub fn refresh_daily(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<bool> {
    let before = state.version();
    let active = update_daily(state, package, now, |_, _, _| Ok(()))?.is_some();
    Ok(active && state.version() != before)
}

struct LoginTrack {
    key: &'static str,
    container: &'static str,
    days: usize,
}

const CHAIN: LoginTrack = LoginTrack { key: "chainLogin", container: CHAIN_LOGIN_CONTAINER, days: CHAIN_DAYS };
const CHECK_IN: LoginTrack = LoginTrack { key: "checkIn", container: CHECKIN_CONTAINER, days: CHECKIN_DAYS };

fn claim_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    track: LoginTrack,
    index: usize,
) -> RuleResult<Option<GrantedItem>> {
    update_daily(state, package, now, |prepared, map, schedule| {
        let history = history_mut(object_mut(map, track.key), "history");
        let slot = some_or!(history.get_mut(index).filter(|v| slot_value(v) == 1), return Ok(None));
        let reward = package.record(OPEN_SERVER_TABLE, DATA_MAP_FIELD, schedule)
            .and_then(|record| reward_at(package, &record, track.container, index));
        if let Some(item) = &reward {
            let bundle = RewardBundle::new(&item.id, item.count, &item.ty);
            let granted = crate::grant_rewards(prepared, Some(package), now, &[bundle])?;
            RuleError::internal_if(granted.is_empty(), "开服签到奖励未发放")?;
            *slot = Value::from(0);
            update_availability(map, track.key, track.days, true);
        }
        Ok(reward)
    }).map(Option::flatten)
}

pub fn chain_login_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> RuleResult<Option<GrantedItem>> {
    if index < 0 || index >= CHAIN_FINAL_INDEX as i64 {
        return Ok(None);
    }
    claim_reward(state, package, now, CHAIN, index as usize)
}

pub fn chain_login_final_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<Vec<GrantedItem>> {
    let reward = claim_reward(state, package, now, CHAIN, CHAIN_FINAL_INDEX)?;
    Ok(reward.into_iter().collect())
}

pub fn open_server_checkin_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> RuleResult<Option<GrantedItem>> {
    if index < 0 || index >= CHECKIN_DAYS as i64 {
        return Ok(None);
    }
    claim_reward(state, package, now, CHECK_IN, index as usize)
}

pub(super) enum Welcome<'a> {
    New,
    Returning(&'a mut Value),
}

impl Welcome<'_> {
    pub(super) fn grant(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        rewards: Vec<RewardBundle>,
    ) -> RuleResult<GrantOutcome> {
        use dtnext_rules_core::backflow::value_i64;
        let mut result = GrantOutcome::default();
        for reward in rewards {
            let batch = std::slice::from_ref(&reward);
            if let Self::Returning(cur) = &mut self {
                if matches!(reward.id.as_str(), "return_credit_token" | "return_credit_token2") && reward.count > 0 {
                    let point = &mut cur["mission"]["point"];
                    *point = json!(value_i64(point).saturating_add(reward.count));
                    result.reward_items.push(reward_item_without_char(&crate::grant::granted_item(&reward)));
                    continue;
                }
            }
            let items = if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
                let (source, expiries) = match &self {
                    Self::New => ("openServerV3", None),
                    Self::Returning(cur) => ("backflow", (reward.item_type == "AP_SUPPLY").then(|| {
                        json!({(&reward.id): value_i64(&cur["finishTs"]).max(crate::reset::next_daily_boundary(now))})
                    })),
                };
                let items = grant_activity_rewards(state, package, now, source, batch, expiries.as_ref())?;
                result.reward_items.extend(items.iter().map(reward_item_without_char));
                items
            } else {
                let granted = grant_rewards_with_chars(state, package, now, batch)?;
                RuleError::internal_if(matches!(self, Self::Returning(_)) && granted.reward_items.is_empty(), "回归奖励无法入账")?;
                result.reward_items.extend(granted.reward_items);
                granted.items
            };
            merge_items(&mut result.items, items);
        }
        Ok(result)
    }
}
