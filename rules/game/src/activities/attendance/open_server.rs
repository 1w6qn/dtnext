// history 中的 1 表示已达成、未领取。客户端的连签 reward 是单个对象或 null，只有终奖 rewards 是数组。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_items, GrantOutcome};
use crate::grant::{grant_activity_rewards, grant_rewards_with_chars, reward_item_without_char};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::reward_claim::slots::HISTORY;

pub(crate) mod missions;
pub mod v3;

pub use dtnext_rules_core::backflow::open_server::OPEN_SERVER_TABLE;

pub const SCHEDULE_FIELD: &str = "Schedule";
pub const DATA_MAP_FIELD: &str = "DataMap";
pub const CHAIN_LOGIN_CONTAINER: &str = "ChainLoginData";
pub const CHECKIN_CONTAINER: &str = "CheckInData";
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
const REFRESH_DAY: &[&str] = &["openServer", "refreshDay"];
const CHAIN_CLAIMED: &[&str] = &["openServer", "chainClaimed"];

fn active_schedule_id(package: &Package, now: i64) -> RuleResult<Option<&str>> {
    let Some(root) = package.root(OPEN_SERVER_TABLE) else { return Ok(None) };
    for row in root.records(SCHEDULE_FIELD) {
        if row.require_i64("StartTs")? <= now && now <= row.require_i64("EndTs")? {
            return Ok(Some(row.require_str("Id")?));
        }
    }
    Ok(None)
}

struct LoginSchedule<'a> {
    chain: Vec<Record<'a>>,
    check_in: Vec<Record<'a>>,
}

impl<'a> LoginSchedule<'a> {
    fn active(package: &'a Package, now: i64) -> RuleResult<Option<Self>> {
        let Some(id) = active_schedule_id(package, now)? else { return Ok(None) };
        let data = package.record(OPEN_SERVER_TABLE, DATA_MAP_FIELD, id)
            .or_internal("开服签到排期缺少奖励配置")?;
        let rewards = |container: &str| -> RuleResult<Vec<Record<'a>>> {
            let list = data.list(container).or_internal("开服签到日程缺失")?;
            let mut rows: Vec<_> = list.records().collect();
            rows.sort_by_key(|row| row.i64("Order"));
            RuleError::internal_if(list.is_empty() || rows.len() != list.len()
                || rows.iter().enumerate().any(|(index, row)| row.i64("Order") != Some(index as i64 + 1)),
                "开服签到奖励日序必须从 1 开始且连续唯一")?;
            Ok(rows)
        };
        let chain = rewards(CHAIN_LOGIN_CONTAINER)?;
        RuleError::internal_if(chain.len() > i64::BITS as usize, "开服连签天数超出已领位图容量")?;
        Ok(Some(Self { chain, check_in: rewards(CHECKIN_CONTAINER)? }))
    }
}

fn reward_item(row: Record<'_>) -> Option<RewardBundle> {
    let item = row.table("Item")?;
    let id = item.nonempty_str("ItemId")?.to_owned();
    let count = item.i64("Count").filter(|&count| count > 0)?;
    Some(RewardBundle::new(id, count, item.enum_name("ItemType", ITEM_TYPE_ENUM)?))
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
    days: usize,
) -> RuleResult {
    let length = {
        let history = history_mut(chain, "history");
        if history.len() >= days {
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

fn advance_checkin(check_in: &mut Map<String, Value>, days: usize) {
    let history = history_mut(check_in, "history");
    if history.len() < days {
        history.push(Value::from(1));
    }
}

fn update_availability(map: &mut Map<String, Value>, key: &str, days: usize, active: bool) {
    let activity = object_mut(map, key);
    let history = history_mut(activity, "history");
    let exhausted = history.len() >= days && history.iter().all(|slot| slot_value(slot) == 0);
    activity.insert("isAvailable".to_string(), Value::Bool(active && !exhausted));
}

fn legacy_resources(package: &Package, now: i64) -> Option<Record<'_>> {
    let constants = package.root(OPEN_SERVER_TABLE)?.table("Constant")?;
    let start = constants.i64("ResFullOpenStartTime")?;
    let end = constants.i64("OpenServerV2EndTime")?;
    (start..=end).contains(&now).then_some(constants)
}

fn set_legacy_resources(full: &mut Map<String, Value>, remain: i64, today: bool) {
    full.insert("isAvailable".into(), Value::Bool(remain > 0));
    full.insert("today".into(), Value::Bool(today));
    full.insert("remain".into(), Value::from(remain));
}

// 旧版在领取第八阶段组奖励时开通。导入档仅续算已有的开通时间。
pub(crate) fn on_guide_group_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
) -> RuleResult {
    if legacy_resources(package, now).and_then(|c| c.nonempty_str("ResFullOpenGuideGroupThreshold")) != Some(group_id)
        || state.get_i64(&["openServer", "fullOpen", "startTs"]).is_some_and(|ts| ts > 0)
    {
        return Ok(());
    }
    let (remain, today) = v3::legacy_resource_progress(package, now, now)
        .or_internal("新人资源全开配置缺失")?;
    let mut full = Map::new();
    full.insert("startTs".into(), Value::from(now));
    set_legacy_resources(&mut full, remain, today);
    state.set_value(&["openServer", "fullOpen"], Value::Object(full))?;
    Ok(())
}

fn ensure_daily(
    state: &mut PlayerState,
    package: &Package,
    map: &mut Map<String, Value>,
    schedule: Option<&LoginSchedule<'_>>,
    now: i64,
) -> RuleResult<bool> {
    object_mut(map, "chainLogin").entry("nowIndex").or_insert(Value::from(-1));
    let full = object_mut(map, "fullOpen");
    full.entry("isAvailable").or_insert(Value::Bool(false));
    full.entry("startTs").or_insert(Value::from(-1));
    full.entry("today").or_insert(Value::Bool(false));
    full.entry("remain").or_insert(Value::from(0));
    if let Some(start) = full.field_i64("startTs").filter(|ts| *ts > 0 && *ts <= now) {
        if let Some((remain, today)) = v3::legacy_resource_progress(package, start, now) {
            set_legacy_resources(full, remain, today);
        } else if legacy_resources(package, now).is_none() {
            set_legacy_resources(full, 0, false);
        }
    }

    let day = crate::reset::game_day_key(now);
    let stored = ext_get_i64(state, REFRESH_DAY);
    if let Some(schedule) = schedule.filter(|_| stored.is_none_or(|previous| day > previous)) {
        ext_set_i64(state, REFRESH_DAY, day)?;
        advance_chain_login(
            state,
            object_mut(map, "chainLogin"),
            day - stored.unwrap_or(day),
            schedule.chain.len(),
        )?;
        advance_checkin(object_mut(map, "checkIn"), schedule.check_in.len());
    }
    for (key, days) in [
        ("chainLogin", schedule.map(|s| s.chain.len())),
        ("checkIn", schedule.map(|s| s.check_in.len())),
    ] {
        update_availability(map, key, days.unwrap_or(0), days.is_some());
    }
    Ok(schedule.is_some() && stored.is_none_or(|previous| day >= previous))
}

// openServer 的历史数组可能仍在 Raw 叶子中，整分区写回，未命中奖励也要提交日刷新。
fn update_daily<'a, T, R>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    select: impl FnOnce(&LoginSchedule<'a>) -> Option<T>,
    apply: impl FnOnce(&mut PlayerState, &mut Map<String, Value>, T) -> RuleResult<R>,
) -> RuleResult<Option<R>> {
    let schedule = LoginSchedule::active(package, now)?;
    let selected = schedule.as_ref().and_then(select);
    if schedule.is_some() && selected.is_none() {
        return Ok(None);
    }
    state.try_update(|prepared| {
        let mut map = read_partition(prepared);
        let active = ensure_daily(prepared, package, &mut map, schedule.as_ref(), now)?;
        let result = selected.filter(|_| active).map(|target| apply(prepared, &mut map, target)).transpose()?;
        prepared.set_value(&["openServer"], Value::Object(map))?;
        Ok(result)
    })
}

pub fn refresh_daily(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<bool> {
    let before = state.version();
    let active = update_daily(state, package, now, |_| Some(()), |prepared, _, _| {
        missions::refresh(prepared, package, now)
    })?.is_some();
    Ok(active && state.version() != before)
}

#[derive(Clone, Copy)]
enum LoginClaim {
    ChainDay(usize),
    ChainFinal,
    CheckIn(usize),
}

impl LoginClaim {
    fn target<'a>(self, schedule: &LoginSchedule<'a>) -> Option<(&'static str, usize, usize, Record<'a>)> {
        let (key, rows, index) = match self {
            Self::ChainDay(index) if index < schedule.chain.len().checked_sub(1)? =>
                ("chainLogin", &schedule.chain, index),
            Self::ChainDay(_) => return None,
            Self::ChainFinal => ("chainLogin", &schedule.chain, schedule.chain.len().checked_sub(1)?),
            Self::CheckIn(index) => ("checkIn", &schedule.check_in, index),
        };
        Some((key, rows.len(), index, *rows.get(index)?))
    }
}

fn claim_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: LoginClaim,
) -> RuleResult<Option<RewardBundle>> {
    update_daily(state, package, now, |s| claim.target(s), |prepared, map, (key, days, index, row)| {
        let history = history_mut(object_mut(map, key), "history");
        let slot = some_or!(history.get_mut(index).filter(|v| slot_value(v) == HISTORY.ready), return Ok(None));
        let item = reward_item(row).or_internal("开服签到奖励配置无效")?;
        let granted = crate::grant_rewards(prepared, Some(package), now, std::slice::from_ref(&item))?;
        RuleError::internal_if(granted.is_empty(), "开服签到奖励未发放")?;
        *slot = Value::from(HISTORY.claimed);
        prepared.record_rule("领取已开放的开服签到档位");
        update_availability(map, key, days, true);
        Ok(Some(item))
    }).map(Option::flatten)
}

pub fn chain_login_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> RuleResult<Option<RewardBundle>> {
    let Ok(index) = usize::try_from(index) else { return Ok(None) };
    claim_reward(state, package, now, LoginClaim::ChainDay(index))
}

pub fn chain_login_final_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<Vec<RewardBundle>> {
    let reward = claim_reward(state, package, now, LoginClaim::ChainFinal)?;
    Ok(reward.into_iter().collect())
}

pub fn open_server_checkin_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    index: i64,
) -> RuleResult<Option<RewardBundle>> {
    let Ok(index) = usize::try_from(index) else { return Ok(None) };
    claim_reward(state, package, now, LoginClaim::CheckIn(index))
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
                    result.reward_items.push(reward_item_without_char(&reward));
                    continue;
                }
            }
            let items = if reward.stores_consumable(package)? {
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
