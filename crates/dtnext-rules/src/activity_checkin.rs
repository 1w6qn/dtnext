//! 基于 ActivityTable 的登录与签到领奖规则。

pub mod dyn_act;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::grant::{RewardBundle, grant_rewards};
use crate::{GrantedItem, RuleError};

const TABLE: &str = "activity_table";
const ROOT_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_ENUM: &str = "enum__Torappu_ActivityType";
const ITEM_ENUM: &str = "enum__Torappu_ItemType";
const MAX_CHECKIN_INDEX: i64 = 366;
const GAME_DAY_OFFSET_SECS: i64 = 4 * 60 * 60;

fn game_day_key(timestamp: i64) -> i64 {
    timestamp
        .saturating_add(GAME_DAY_OFFSET_SECS)
        .div_euclid(86_400)
}

fn bad_request(message: impl Into<String>) -> RuleError {
    RuleError::bad_request(message)
}

fn request_string<'a>(body: &'a Value, field: &str) -> Result<&'a str, RuleError> {
    body.get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| bad_request(format!("{field} 必须是非空字符串")))
}

fn request_index(body: &Value) -> Result<i64, RuleError> {
    let index = body
        .get("index")
        .and_then(Value::as_i64)
        .ok_or_else(|| bad_request("index 必须是整数"))?;
    if !(1..=MAX_CHECKIN_INDEX).contains(&index) {
        return Err(bad_request("index 超出签到配置范围"));
    }
    Ok(index)
}

fn dict_entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let list = record.list(field)?;
    (0..list.len()).find_map(|index| {
        let row = list.table(index)?;
        (row.str("Key") == Some(key)).then_some(row)
    })
}

fn dict_value<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    dict_entry(record, field, key)?.table("Value")
}

fn dict_int_entry<'a>(record: Record<'a>, field: &str, key: i64) -> Option<Record<'a>> {
    let list = record.list(field)?;
    (0..list.len()).find_map(|index| {
        let row = list.table(index)?;
        (row.i64("Key") == Some(key)).then_some(row)
    })
}

fn detail<'a>(package: &'a Package, field: &str, key: &str) -> Option<Record<'a>> {
    let root = package.root_record(TABLE, ROOT_CLASS)?;
    let activity = root.table("Activity")?;
    dict_value(activity, field, key)
}

fn activity_type(package: &Package, activity_id: &str) -> Result<String, RuleError> {
    let basic = package
        .record(TABLE, "BasicInfo", activity_id)
        .ok_or_else(|| bad_request(format!("未知活动: {activity_id}")))?;
    if basic.str("Id") != Some(activity_id) {
        return Err(bad_request(format!("未知活动: {activity_id}")));
    }
    let activity_type = basic
        .i64("Type")
        .and_then(|value| package.enum_name(ACTIVITY_ENUM, value))
        .ok_or_else(|| bad_request(format!("活动类型无效: {activity_id}")))?;
    Ok(activity_type.to_string())
}

fn require_type(package: &Package, activity_id: &str, expected: &str) -> Result<(), RuleError> {
    let actual = activity_type(package, activity_id)?;
    if actual != expected {
        return Err(bad_request(format!(
            "活动 {activity_id} 类型为 {actual}，不支持此路由"
        )));
    }
    Ok(())
}

fn activity_window(
    package: &Package,
    activity_id: &str,
    now: i64,
) -> Result<(i64, i64), RuleError> {
    let basic = package
        .record(TABLE, "BasicInfo", activity_id)
        .ok_or_else(|| bad_request(format!("未知活动: {activity_id}")))?;
    let start = basic
        .i64("StartTime")
        .filter(|value| *value > 0)
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 缺少有效 StartTime")))?;
    let end = basic
        .i64("RewardEndTime")
        .filter(|value| *value >= start)
        .or_else(|| basic.i64("EndTime").filter(|value| *value >= start))
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 缺少有效领奖截止时间")))?;
    if now < start || now > end {
        return Err(bad_request(format!(
            "活动 {activity_id} 当前不在领奖时间内"
        )));
    }
    Ok((start, end))
}

fn reward_list(
    package: &Package,
    list: dtnext_data::List<'_>,
    allow_empty: bool,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let item = list
            .table(index)
            .ok_or_else(|| RuleError::internal("活动奖励列表包含无效条目"))?;
        let id = item
            .str("Id")
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| RuleError::internal("活动奖励缺少物品 id"))?;
        let count = item
            .i64("Count")
            .filter(|value| *value > 0)
            .ok_or_else(|| RuleError::internal(format!("活动奖励数量无效: {id}")))?;
        let item_type = item
            .i64("Type")
            .and_then(|value| package.enum_name(ITEM_ENUM, value))
            .filter(|value| *value != "NONE")
            .ok_or_else(|| RuleError::internal(format!("活动奖励类型无效: {id}")))?;
        rewards.push(RewardBundle::new(id, count, item_type));
    }
    if rewards.is_empty() && !allow_empty {
        return Err(RuleError::internal("活动奖励配置为空"));
    }
    Ok(rewards)
}

fn rewards_from_record(
    package: &Package,
    record: Record<'_>,
    field: &str,
) -> Result<Vec<RewardBundle>, RuleError> {
    let list = record
        .list(field)
        .ok_or_else(|| RuleError::internal(format!("活动配置缺少 {field}")))?;
    reward_list(package, list, false)
}

fn granted_json(items: &[GrantedItem]) -> Value {
    Value::Array(items.iter().map(GrantedItem::to_json).collect())
}

fn response_field(name: &str, items: &[GrantedItem]) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert(name.to_string(), granted_json(items));
    fields
}

fn response_checkin(items: &[GrantedItem]) -> Map<String, Value> {
    let mut fields = response_field("items", items);
    fields.insert("result".to_string(), Value::from(0));
    fields
}

fn state_object(value: Option<Value>, label: &str) -> Result<Map<String, Value>, RuleError> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(object)) => Ok(object),
        Some(_) => Err(RuleError::internal(format!("玩家 {label} 存档结构无效"))),
    }
}

fn claim_once(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    partition: &str,
    activity_id: &str,
    marker: &str,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let existing = state.get(&["activity", partition, activity_id]);
    let mut activity = state_object(existing, "活动")?;
    match activity.get(marker) {
        None => {}
        Some(value) => match value.as_i64() {
            Some(0) => return Ok(Vec::new()),
            Some(1) => {}
            _ => return Err(RuleError::internal("玩家活动领取标记无效")),
        },
    }

    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("活动奖励未实际发放"));
    }
    activity.insert(marker.to_string(), Value::from(0));
    prepared.set_value(
        &["activity", partition, activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    Ok(items)
}

fn login_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    activity_partition: &str,
    detail_field: &str,
    expected_type: &str,
    response: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, expected_type)?;
    activity_window(package, activity_id, now)?;
    let config = dict_value(
        package
            .root_record(TABLE, ROOT_CLASS)
            .and_then(|root| root.table("Activity"))
            .ok_or_else(|| RuleError::internal("内容包缺少 Activity 配置"))?,
        detail_field,
        activity_id,
    )
    .ok_or_else(|| RuleError::bad_request(format!("活动 {activity_id} 没有对应奖励配置")))?;
    let rewards = rewards_from_record(package, config, "ItemList")?;
    let items = claim_once(
        state,
        package,
        now,
        activity_partition,
        activity_id,
        "reward",
        &rewards,
    )?;
    Ok(response_field(response, &items))
}

fn checkin_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    expected_type: &str,
    detail_field: &str,
    request_index: i64,
    dyn_opt: Option<&str>,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, expected_type)?;
    let (start, _) = activity_window(package, activity_id, now)?;
    let max_available = game_day_key(now)
        .saturating_sub(game_day_key(start))
        .saturating_add(1)
        .clamp(1, MAX_CHECKIN_INDEX);
    if request_index > max_available {
        return Err(bad_request("该签到档位尚未开放"));
    }

    let root = package
        .root_record(TABLE, ROOT_CLASS)
        .and_then(|root| root.table("Activity"))
        .ok_or_else(|| RuleError::internal("内容包缺少 Activity 配置"))?;
    let config = dict_value(root, detail_field, activity_id)
        .ok_or_else(|| RuleError::bad_request(format!("活动 {activity_id} 没有签到配置")))?;
    let daily_entry = dict_int_entry(config, "CheckInList", request_index)
        .ok_or_else(|| bad_request("签到档位不存在"))?;
    let daily = daily_entry
        .table("Value")
        .ok_or_else(|| RuleError::internal("签到档位配置无效"))?;
    let rewards = if daily.bool("IsDynItem") == Some(true) {
        let option = dyn_opt
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| bad_request("动态签到必须提供 dynOpt"))?;
        let dynamic = config
            .table("DynCheckInData")
            .ok_or_else(|| RuleError::internal("动态签到配置缺少 DynCheckInData"))?;
        let item_entry = dict_entry(dynamic, "DynItemDict", option)
            .ok_or_else(|| bad_request("dynOpt 不属于该活动的动态签到选项"))?;
        let list = item_entry
            .list("Value")
            .ok_or_else(|| RuleError::internal("动态签到奖励列表无效"))?;
        reward_list(package, list, false)?
    } else {
        rewards_from_record(package, daily, "ItemList")?
    };

    let existing = state.get(&["activity", expected_type, activity_id]);
    let mut activity = state_object(existing, "活动签到")?;
    let history_value = activity.remove("history");
    let mut history = match history_value {
        None => Vec::new(),
        Some(Value::Array(history)) => history,
        Some(_) => return Err(RuleError::internal("玩家签到 history 不是数组")),
    };
    let index = usize::try_from(request_index).map_err(|_| bad_request("签到档位无效"))?;
    match history.get(index) {
        Some(value) => match value.as_i64() {
            Some(0) => return Ok(response_checkin(&[])),
            Some(1) | None => {}
            Some(_) => return Err(RuleError::internal("玩家签到 history 标记无效")),
        },
        None => {}
    }

    let last_ts = match activity.get("lastTs") {
        None => 0,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| RuleError::internal("玩家活动 lastTs 无效"))?,
    };
    if last_ts > now {
        return Err(bad_request("当前时间早于存档中的签到时间"));
    }
    if last_ts > 0 && game_day_key(last_ts) >= game_day_key(now) {
        return Err(bad_request("今天已领取过该活动签到奖励"));
    }

    let target = index;
    if target > MAX_CHECKIN_INDEX as usize {
        return Err(bad_request("签到档位超出范围"));
    }
    history.resize_with(target + 1, || Value::from(1));
    for value in &mut history {
        match value.as_i64() {
            Some(0 | 1) => {}
            None => *value = Value::from(1),
            Some(_) => return Err(RuleError::internal("玩家签到 history 标记无效")),
        }
    }
    history[target] = Value::from(0);

    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("活动签到奖励未实际发放"));
    }
    activity.insert("history".to_string(), Value::Array(history));
    activity.insert("lastTs".to_string(), Value::from(now));
    prepared.set_value(
        &["activity", expected_type, activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    Ok(response_checkin(&items))
}

fn switch_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    reward_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, "SWITCH_ONLY")?;
    activity_window(package, activity_id, now)?;
    let root = package
        .root_record(TABLE, ROOT_CLASS)
        .and_then(|root| root.table("Activity"))
        .ok_or_else(|| RuleError::internal("内容包缺少 Activity 配置"))?;
    let config = dict_value(root, "SwitchCheckinData", activity_id)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 没有开关签到配置")))?;
    let row = dict_entry(config, "Rewards", reward_id)
        .ok_or_else(|| bad_request(format!("活动奖励不存在: {reward_id}")))?;
    let list = row
        .list("Value")
        .ok_or_else(|| RuleError::internal("开关活动奖励列表无效"))?;
    let rewards = reward_list(package, list, false)?;
    let existing = state.get(&["activity", "SWITCH_ONLY", activity_id]);
    let mut activity = state_object(existing, "开关活动")?;
    match activity.get(reward_id) {
        None => {}
        Some(value) => match value.as_i64() {
            Some(0) => return Ok(response_field("items", &[])),
            Some(1) => {}
            _ => return Err(RuleError::internal("玩家开关活动领取标记无效")),
        },
    }
    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("开关活动奖励未实际发放"));
    }
    activity.insert(reward_id.to_string(), Value::from(0));
    prepared.set_value(
        &["activity", "SWITCH_ONLY", activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    Ok(response_field("items", &items))
}

fn all_player_sync(
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, "CHECKIN_ALL_PLAYER")?;
    activity_window(package, activity_id, now)?;
    detail(package, "AllPlayerCheckinData", activity_id)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 没有全服签到配置")))?;
    Ok(Map::new())
}

fn all_player_behavior_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, "CHECKIN_ALL_PLAYER")?;
    activity_window(package, activity_id, now)?;
    let config = detail(package, "AllPlayerCheckinData", activity_id)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 没有全服签到配置")))?;
    let existing = state.get(&["activity", "CHECKIN_ALL_PLAYER", activity_id]);
    let mut activity = state_object(existing, "全服签到")?;
    let records = state_object(activity.get("allRecord").cloned(), "全服行为记录")?;
    let statuses = state_object(activity.get("allRewardStatus").cloned(), "全服奖励领取记录")?;

    let behavior_rows = config
        .list("PubBhvs")
        .ok_or_else(|| RuleError::internal("全服签到配置缺少 PubBhvs"))?;
    let mut configured = Vec::with_capacity(behavior_rows.len());
    for index in 0..behavior_rows.len() {
        let row = behavior_rows
            .table(index)
            .ok_or_else(|| RuleError::internal("全服行为配置包含无效条目"))?;
        let id = row
            .str("Key")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuleError::internal("全服行为配置缺少 id"))?;
        let data = row
            .table("Value")
            .ok_or_else(|| RuleError::internal("全服行为配置值无效"))?;
        configured.push((id.to_string(), data));
    }
    configured.sort_by(|left, right| left.0.cmp(&right.0));

    let mut reward_batches = Vec::new();
    for (id, row) in configured {
        match statuses.get(&id) {
            None => {}
            Some(value) => match value.as_i64() {
                Some(0) => {}
                Some(1) => continue,
                _ => return Err(RuleError::internal(format!("全服行为领取状态无效: {id}"))),
            },
        }
        let required = row
            .i64("RequiringValue")
            .filter(|value| *value > 0)
            .ok_or_else(|| RuleError::internal(format!("全服行为门槛无效: {id}")))?;
        let progress = match records.get(&id) {
            None => 0,
            Some(value) => value
                .as_i64()
                .ok_or_else(|| RuleError::internal(format!("全服行为进度无效: {id}")))?,
        };
        if progress < 0 {
            return Err(RuleError::internal(format!("全服行为进度无效: {id}")));
        }
        if progress < required {
            continue;
        }
        let rewards = rewards_from_record(package, row, "Rewards")?;
        reward_batches.push((id, rewards));
    }
    if reward_batches.is_empty() {
        return Ok(response_checkin(&[]));
    }

    let mut prepared = state.fork();
    let mut items = Vec::new();
    let mut updates = Map::new();
    for (id, rewards) in reward_batches {
        let granted = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
        if granted.is_empty() {
            return Err(RuleError::internal(format!("全服行为奖励未实际发放: {id}")));
        }
        items.extend(granted.into_iter().map(|item| item.to_json()));
        updates.insert(id, Value::from(1));
    }

    let mut statuses = statuses;
    statuses.extend(updates);
    activity.insert("allRewardStatus".to_string(), Value::Object(statuses));
    prepared.set_value(
        &["activity", "CHECKIN_ALL_PLAYER", activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    let mut fields = Map::new();
    fields.insert("result".to_string(), Value::from(0));
    fields.insert("items".to_string(), Value::Array(items));
    Ok(fields)
}

fn unsupported_reward_route(
    package: &Package,
    activity_id: &str,
    expected_type: &str,
    reason: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, expected_type)?;
    Err(bad_request(format!(
        "{expected_type} 活动暂不支持领奖: {reason}"
    )))
}

fn require_dyn_act_config(package: &Package, activity_id: &str) -> Result<Value, RuleError> {
    let root = package
        .root_record(TABLE, ROOT_CLASS)
        .ok_or_else(|| RuleError::internal("内容包缺少 ActivityTable"))?;
    let entry = dict_entry(root, "DynActs", activity_id)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 缺少 DynActs 配置")))?;
    let encoded = entry
        .table("Value")
        .and_then(|value| value.str("Base64"))
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 的 DynActs 数据无效")))?;
    let decoded = dyn_act::decode_dyn_act(encoded);
    if decoded.as_object().map_or(true, Map::is_empty) {
        return Err(RuleError::internal(format!(
            "活动 {activity_id} 的 DynActs 配置无法解析"
        )));
    }
    Ok(decoded)
}

fn dyn_act_rewards(
    package: &Package,
    activity_id: &str,
) -> Result<(Vec<RewardBundle>, i64), RuleError> {
    let decoded = require_dyn_act_config(package, activity_id)?;
    let day_count = decoded
        .get("dayCount")
        .and_then(Value::as_i64)
        .filter(|count| (1..=MAX_CHECKIN_INDEX).contains(count))
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 的 dayCount 无效")))?;
    let reward_rows = decoded
        .get("rewardItemPerDay")
        .and_then(Value::as_object)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 缺少 rewardItemPerDay 配置")))?;
    let mut entries = reward_rows
        .iter()
        .map(|(key, value)| {
            key.parse::<usize>()
                .map(|index| (index, value))
                .map_err(|_| RuleError::internal(format!("活动 {activity_id} 奖励索引无效")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|(index, _)| *index);
    if entries.is_empty()
        || entries
            .iter()
            .enumerate()
            .any(|(expected, (actual, _))| expected != *actual)
    {
        return Err(RuleError::internal(format!(
            "活动 {activity_id} 的每日奖励列表不完整"
        )));
    }

    let mut rewards = Vec::with_capacity(entries.len());
    for (_, value) in entries {
        let item = value
            .as_object()
            .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 奖励条目无效")))?;
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 奖励缺少物品 id")))?;
        let count = item
            .get("count")
            .and_then(Value::as_i64)
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 奖励数量无效")))?;
        let configured_type = item
            .get("type")
            .and_then(Value::as_str)
            .filter(|item_type| !item_type.trim().is_empty())
            .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 奖励缺少物品类型")))?;
        let item_type = crate::item::item_type_name(package, id)
            .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 奖励物品未知: {id}")))?;
        if item_type != configured_type {
            return Err(RuleError::internal(format!(
                "活动 {activity_id} 奖励物品类型不匹配: {id}"
            )));
        }
        rewards.push(RewardBundle::new(id, count, item_type));
    }
    Ok((rewards, day_count))
}

fn checkin_access_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, "CHECKIN_ACCESS")?;
    activity_window(package, activity_id, now)?;
    let (rewards, max_rewards) = dyn_act_rewards(package, activity_id)?;
    let existing = state.get(&["activity", "CHECKIN_ACCESS", activity_id]);
    let mut activity = state_object(existing, "解锁签到")?;
    let last_ts = match activity.get("lastTs") {
        None => 0,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| RuleError::internal("活动签到 lastTs 无效"))?,
    };
    if last_ts > now {
        return Err(bad_request("当前时间早于存档中的签到时间"));
    }
    if last_ts > 0 && game_day_key(last_ts) >= game_day_key(now) {
        return Ok(response_field("items", &[]));
    }
    let rewards_count = match activity.get("rewardsCount") {
        None => 0,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| RuleError::internal("活动签到次数无效"))?,
    };
    if rewards_count < 0 {
        return Err(RuleError::internal("活动签到次数无效"));
    }
    if rewards_count >= max_rewards {
        return Ok(response_field("items", &[]));
    }

    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("动态签到奖励未实际发放"));
    }
    activity.insert("rewardsCount".to_string(), Value::from(rewards_count + 1));
    activity
        .entry("currentStatus".to_string())
        .or_insert_with(|| Value::from(0));
    activity.insert("lastTs".to_string(), Value::from(now));
    prepared.set_value(
        &["activity", "CHECKIN_ACCESS", activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    Ok(response_field("items", &items))
}

fn nonnegative_counter(
    activity: &Map<String, Value>,
    field: &str,
    default: i64,
) -> Result<i64, RuleError> {
    match activity.get(field) {
        None => Ok(default),
        Some(value) => value
            .as_i64()
            .filter(|value| *value >= 0)
            .ok_or_else(|| RuleError::internal(format!("签到对决状态 {field} 无效"))),
    }
}

fn versus_sign(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    body: &Value,
) -> Result<Map<String, Value>, RuleError> {
    let activity_id = request_string(body, "actId")?;
    require_type(package, activity_id, "CHECKIN_VS")?;
    activity_window(package, activity_id, now)?;
    let taste_choice = body
        .get("tasteChoice")
        .and_then(Value::as_i64)
        .filter(|choice| matches!(choice, 1 | 2))
        .ok_or_else(|| bad_request("tasteChoice 必须为 1 或 2"))?;
    let config = detail(package, "VersusCheckInData", activity_id)
        .ok_or_else(|| bad_request(format!("活动 {activity_id} 没有签到对决配置")))?;

    let existing = state.get(&["activity", "CHECKIN_VS", activity_id]);
    let mut activity = state_object(existing, "签到对决")?;
    let signed_count = nonnegative_counter(&activity, "signedCnt", 0)?;
    let available_count = nonnegative_counter(&activity, "availSignCnt", 1)?;
    if signed_count >= available_count {
        return Ok(response_field("items", &[]));
    }

    let next_index = signed_count
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("签到对决天数溢出"))?;
    let entry = dict_int_entry(config, "CheckInDict", next_index)
        .ok_or_else(|| bad_request("签到对决奖励档位不存在"))?;
    let reward_record = entry
        .table("Value")
        .ok_or_else(|| RuleError::internal("签到对决奖励档位无效"))?;
    let rewards = rewards_from_record(package, reward_record, "RewardList")?;
    let sweet_vote = nonnegative_counter(&activity, "sweetVote", 0)?;
    let salty_vote = nonnegative_counter(&activity, "saltyVote", 0)?;

    activity.insert("signedCnt".to_string(), Value::from(next_index));
    activity.insert("canVote".to_string(), Value::Bool(false));
    activity.insert(
        "sweetVote".to_string(),
        Value::from(sweet_vote.saturating_add(i64::from(taste_choice == 1))),
    );
    activity.insert(
        "saltyVote".to_string(),
        Value::from(salty_vote.saturating_add(i64::from(taste_choice == 2))),
    );
    activity.insert("todayVoteState".to_string(), Value::from(2));
    activity
        .entry("voteRewardState".to_string())
        .or_insert_with(|| Value::from(0));
    activity
        .entry("socialState".to_string())
        .or_insert_with(|| Value::from(2));
    activity
        .entry("actDay".to_string())
        .or_insert_with(|| Value::from(1));

    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("签到对决奖励未实际发放"));
    }
    prepared.set_value(
        &["activity", "CHECKIN_VS", activity_id],
        Value::Object(activity),
    )?;
    *state = prepared;
    Ok(response_field("items", &items))
}

fn resolve_checkin_access_id(package: &Package, now: i64) -> Result<String, RuleError> {
    let mut activity_ids = package
        .keys(TABLE, "BasicInfo")
        .ok_or_else(|| RuleError::internal("内容包缺少活动索引"))?;
    activity_ids.sort();
    activity_ids
        .into_iter()
        .find(|activity_id| {
            activity_id.ends_with("access")
                && require_type(package, activity_id, "CHECKIN_ACCESS").is_ok()
                && activity_window(package, activity_id, now).is_ok()
                && require_dyn_act_config(package, activity_id).is_ok()
        })
        .ok_or_else(|| bad_request("当前没有可领取的解锁签到活动"))
}

fn unsupported_dyn_act_route(
    package: &Package,
    activity_id: &str,
    expected_type: &str,
    reason: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, activity_id, expected_type)?;
    require_dyn_act_config(package, activity_id)?;
    Err(bad_request(format!(
        "{expected_type} 活动暂不支持领奖: {reason}"
    )))
}

/// 处理受支持的活动领奖路由，返回待合并到响应的字段。
pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    path: &str,
    body: &Value,
) -> Result<Value, RuleError> {
    let route = path.trim_matches('/');
    let route = route.strip_prefix("activity/").unwrap_or(route);
    let fields = match route {
        "getActivityCheckInReward" => {
            let activity_id = request_string(body, "activityId")?;
            let index = request_index(body)?;
            checkin_rewards(
                state,
                package,
                now,
                activity_id,
                "CHECKIN_ONLY",
                "DefaultCheckinData",
                index,
                body.get("dynOpt").and_then(Value::as_str),
            )?
        }
        "loginOnly/getReward" => {
            let activity_id = request_string(body, "activityId")?;
            let config = detail(package, "DefaultLoginData", activity_id)
                .ok_or_else(|| bad_request(format!("活动 {activity_id} 没有登录奖励配置")))?;
            let rewards = rewards_from_record(package, config, "ItemList")?;
            require_type(package, activity_id, "LOGIN_ONLY")?;
            activity_window(package, activity_id, now)?;
            let items = claim_once(
                state,
                package,
                now,
                "LOGIN_ONLY",
                activity_id,
                "reward",
                &rewards,
            )?;
            response_field("reward", &items)
        }
        "prayOnly/getReward" | "loginOnlyUnique/getReward" => {
            let activity_id = request_string(body, "activityId")?;
            let (expected_type, partition, response) = if route.starts_with("prayOnly/") {
                ("PRAY_ONLY", "PRAY_ONLY", "rewards")
            } else {
                ("UNIQUE_ONLY", "UNIQUE_ONLY", "reward")
            };
            login_claim(
                state,
                package,
                now,
                activity_id,
                partition,
                "DefaultLoginData",
                expected_type,
                response,
            )?
        }
        "getSwitchOnlyReward" => {
            let activity_id = request_string(body, "activityId")?;
            let reward_id = request_string(body, "reward")?;
            switch_claim(state, package, now, activity_id, reward_id)?
        }
        "checkinAllPlayer/getActivityCheckInReward" => {
            let activity_id = request_string(body, "activityId")?;
            let index = request_index(body)?;
            checkin_rewards(
                state,
                package,
                now,
                activity_id,
                "CHECKIN_ALL_PLAYER",
                "AllPlayerCheckinData",
                index,
                None,
            )?
        }
        "checkinAllPlayer/syncBehaviorData" => {
            let activity_id = request_string(body, "activityId")?;
            all_player_sync(package, now, activity_id)?
        }
        "checkinAllPlayer/getAllBehaviorReward" => {
            let activity_id = request_string(body, "activityId")?;
            all_player_behavior_rewards(state, package, now, activity_id)?
        }
        "actCheckinvs/sign" | "actcheckinvs/sign" => versus_sign(state, package, now, body)?,
        "getActivityCheckInVideoReward" => {
            let activity_id = request_string(body, "activityId")?;
            unsupported_dyn_act_route(
                package,
                activity_id,
                "CHECKIN_VIDEO",
                "玩家状态中没有可验证的领取标记",
            )?
        }
        "getCheckInReward" => {
            let activity_id = request_string(body, "activityId")?;
            match activity_type(package, activity_id)?.as_str() {
                "CHECKIN_ACCESS" => checkin_access_claim(state, package, now, activity_id)?,
                "BLESS_ONLY" => unsupported_dyn_act_route(
                    package,
                    activity_id,
                    "BLESS_ONLY",
                    "动态签到配置无法唯一确定本次奖励与领取状态",
                )?,
                _ => return Err(bad_request("活动类型不支持 getCheckInReward")),
            }
        }
        "changeFestivalChar" | "actBlessOnly/changeFestivalChar" => {
            let activity_id = request_string(body, "activityId")?;
            unsupported_reward_route(
                package,
                activity_id,
                "BLESS_ONLY",
                "无法从当前活动配置验证角色与档位的对应关系",
            )?
        }
        "actBlessOnly/getCheckInReward" => {
            let activity_id = request_string(body, "activityId")?;
            unsupported_dyn_act_route(
                package,
                activity_id,
                "BLESS_ONLY",
                "端点没有档位参数且无可靠领取标记",
            )?
        }
        "actCheckinAccess/getCheckInReward" => {
            let activity_id = match body
                .get("activityId")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
            {
                Some(activity_id) => activity_id.to_string(),
                None => resolve_checkin_access_id(package, now)?,
            };
            checkin_access_claim(state, package, now, &activity_id)?
        }
        "year5General/getInfReward" => {
            let activity_id = request_string(body, "activityId")?;
            unsupported_reward_route(
                package,
                activity_id,
                "YEAR_5_GENERAL",
                "领取条件依赖主题曲理智消耗进度，当前状态没有该计数器",
            )?
        }
        _ => return Err(bad_request(format!("不支持的活动签到路由: {path}"))),
    };
    Ok(Value::Object(fields))
}
