mod action;
pub mod all_player;
pub(crate) mod avg_only;
mod flip_only;
pub mod float_parade;
mod grid_gacha;
mod login_variants;
mod special;
mod versus;
mod video_bless;
pub(crate) mod year5;

pub use action::{claim, CheckinAction};

use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::dyn_act::require_dyn_act_config;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM as ITEM_ENUM;
use dtnext_rules_core::tables::{ACTIVITY_TABLE as TABLE, ACTIVITY_ENUM};
use dtnext_rules_core::reward::RewardDecodeError;
use crate::activities::shared::tables::{detail_entries, first_detail as detail};
use crate::april_fool;
use crate::reward_claim::slots::{ClaimFlag, HISTORY};
use crate::reset::{game_day_key, latest_game_day_start};
use crate::grant::{grant_activity_rewards, grant_rewards_with_chars};

const MAX_CHECKIN_INDEX: i64 = 366;
const SWITCH: ClaimFlag = ClaimFlag { ready: 1, claimed: 2 };

/// 各平台播放量达标后，由运营记录的奖励解锁时刻。
pub type SwitchReleases = BTreeMap<String, BTreeMap<String, i64>>;

fn require_string<'a>(value: Option<&'a str>, field: &str) -> RuleResult<&'a str> {
    value
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{field} 必须是非空字符串")))
}

fn checkin_index(index: Option<i64>) -> RuleResult<i64> {
    let index = index.or_bad_request("index 必须是整数")?;
    RuleError::reject_if(!(0..MAX_CHECKIN_INDEX).contains(&index), "index 超出签到配置范围")?;
    Ok(index)
}

fn dict_int_entry<'a>(record: Record<'a>, field: &str, key: i64) -> Option<Record<'a>> {
    record.list(field)?.find_by_i64("Key", key)
}

fn basic_info<'a>(package: &'a Package, id: &str) -> RuleResult<Record<'a>> {
    package.record(TABLE, "BasicInfo", id)
        .ok_or_else(|| RuleError::bad_request(format!("未知活动: {id}")))
}

fn activity_type<'a>(package: &'a Package, activity_id: &str) -> RuleResult<&'a str> {
    let basic = basic_info(package, activity_id)?;
    if basic.str("Id") != Some(activity_id) {
        return Err(RuleError::bad_request(format!("未知活动: {activity_id}")));
    }
    activity_row_type(package, basic)
        .ok_or_else(|| RuleError::bad_request(format!("活动类型无效：{activity_id}")))
}

fn require_type(package: &Package, activity_id: &str, expected: &str) -> RuleResult {
    let actual = activity_type(package, activity_id)?;
    if actual != expected {
        return Err(RuleError::bad_request(format!(
            "活动 {activity_id} 类型为 {actual}，不支持此路由"
        )));
    }
    Ok(())
}

fn reward_window(row: Record<'_>) -> Option<std::ops::RangeInclusive<i64>> {
    let start = row.i64("StartTime").filter(|start| *start > 0)?;
    let reward_end = row.i64("RewardEndTime")?;
    let end = if reward_end >= start { reward_end } else {
        row.i64("EndTime").filter(|end| *end >= start)?
    };
    Some(start..=end)
}

fn activity_window(package: &Package, activity_id: &str, now: i64) -> RuleResult<(i64, Option<i64>)> {
    let basic = basic_info(package, activity_id)?;
    let window = reward_window(basic)
        .ok_or_else(|| RuleError::internal(format!("活动 {activity_id} 缺少有效领奖时间")))?;
    if !window.contains(&now) {
        return Err(RuleError::bad_request(format!(
            "活动 {activity_id} 当前不在领奖时间内"
        )));
    }
    Ok((*window.start(), basic.i64("EndTime")))
}

fn checkin_window(package: &Package, id: &str, now: i64) -> RuleResult<(i64, i64)> {
    let (start, end) = activity_window(package, id, now)?;
    let end = end.filter(|end| *end >= start)
        .ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少有效结束时间")))?;
    Ok((start, end))
}

fn active_switches(package: &Package, now: i64) -> impl Iterator<Item = (&str, Record<'_>)> {
    detail_entries(package, "SwitchCheckinData").filter(move |(id, _)| {
        package.record(TABLE, "BasicInfo", id).is_some_and(|row| {
            activity_row_type(package, row) == Some("SWITCH_ONLY")
                && reward_window(row).is_some_and(|window| window.contains(&now))
        })
    })
}

fn reward_list(package: &Package, list: dtnext_data::List<'_>) -> RuleResult<Vec<RewardBundle>> {
    let mut rewards = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let item = list.table(index).or_internal("活动奖励列表包含无效条目")?;
        rewards.push(reward_from_record(package, item)?);
    }
    RuleError::internal_if(rewards.is_empty(), "活动奖励配置为空")?;
    Ok(rewards)
}

fn reward_from_record(package: &Package, item: Record<'_>) -> RuleResult<RewardBundle> {
    RewardBundle::try_from_record(package, item, |id| !id.trim().is_empty()).map_err(|error| {
        let id = item.str("Id").unwrap_or_default();
        match error {
            RewardDecodeError::InvalidRecord => RuleError::internal("活动奖励列表包含无效条目"),
            RewardDecodeError::MissingId => RuleError::internal("活动奖励缺少物品 id"),
            RewardDecodeError::InvalidCount => RuleError::internal(format!("活动奖励数量无效: {id}")),
            RewardDecodeError::InvalidType => RuleError::internal(format!("活动奖励类型无效: {id}")),
        }
    })
}

fn rewards_from_record(
    package: &Package,
    record: Record<'_>,
    field: &str,
) -> RuleResult<Vec<RewardBundle>> {
    let list = record
        .list(field)
        .ok_or_else(|| RuleError::internal(format!("活动配置缺少 {field}")))?;
    reward_list(package, list)
}

fn granted_json(items: &[GrantedItem]) -> Value {
    Value::Array(items.iter().map(GrantedItem::to_json).collect())
}

fn response_field(name: &str, items: &[GrantedItem]) -> Map<String, Value> {
    Map::from_iter([(name.to_owned(), granted_json(items))])
}

#[derive(Clone, Copy)]
struct Event<'a> {
    package: &'a Package,
    now: i64,
    id: &'a str,
}

impl Event<'_> {
    fn grant(self, state: &mut PlayerState, rewards: &[RewardBundle], expiries: Option<&Value>) -> RuleResult<Vec<GrantedItem>> {
        grant_activity_rewards(state, self.package, self.now, self.id, rewards, expiries)
    }

    fn grant_orundum(self, state: &mut PlayerState, count: i64) -> RuleResult<Vec<GrantedItem>> {
        self.grant(state, &[RewardBundle::new("4003", count, "DIAMOND_SHD")], None)
    }

    // 登录和签到按配置顺序逐项回执，只有唯一登录的收藏品走图鉴发放。
    fn grant_login(self, state: &mut PlayerState, rewards: &[RewardBundle], config: Option<Record<'_>>) -> RuleResult<Value> {
        let expiries = config.map(flat_expiries);
        let mut items = Vec::new();
        for reward in rewards {
            let batch = std::slice::from_ref(reward);
            let granted = match reward.item_type.as_str() {
                "CHAR" => {
                    items.extend(grant_rewards_with_chars(state, self.package, self.now, batch)?.reward_items);
                    continue;
                }
                "ITEM_PACK" | "MAGAZINE_LEAF" | "STICKER" if config.is_none() => {
                    crate::grant::gallery::grant_bundles(state, self.package, self.now, batch)?
                }
                _ => self.grant(state, batch, expiries.as_ref())?,
            };
            items.extend(granted.iter().map(GrantedItem::to_json));
        }
        Ok(Value::Array(items))
    }
}

fn orundum_receipt(count: i64) -> GrantedItem {
    GrantedItem {
        id: "4003".into(),
        count,
        ty: "DIAMOND_SHD".into(),
    }
}

fn response_checkin(items: &[GrantedItem]) -> Map<String, Value> {
    let mut fields = response_field("items", items);
    fields.insert("result".to_string(), Value::from(0));
    fields
}

fn state_object(value: Option<Value>, label: &str) -> RuleResult<Map<String, Value>> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(object)) => Ok(object),
        Some(_) => Err(RuleError::internal(format!("玩家 {label} 存档结构无效"))),
    }
}

fn required_field<'a>(value: &'a Value, field: &str) -> RuleResult<&'a Value> {
    value
        .get(field)
        .ok_or_else(|| RuleError::internal(format!("动态活动缺少 {field}")))
}

fn json_rewards(package: &Package, value: &Value) -> RuleResult<Vec<RewardBundle>> {
    let rows = value.as_array().or_internal("动态活动奖励不是列表")?;
    RuleError::internal_if(rows.is_empty(), "动态活动奖励列表为空")?;
    rows.iter().map(|item| json_reward(package, item)).collect()
}

fn json_reward(package: &Package, item: &Value) -> RuleResult<RewardBundle> {
    let id = item["id"].as_str().filter(|id| !id.is_empty()).or_internal("动态活动奖励缺少物品 ID")?;
    let count = item["count"]
        .as_i64()
        .filter(|count| *count > 0)
        .ok_or_else(|| RuleError::internal(format!("动态活动奖励数量无效：{id}")))?;
    let item_type = package.enum_text(ITEM_ENUM, &item["type"])
        .filter(|name| *name != "NONE")
        .ok_or_else(|| RuleError::internal(format!("动态活动奖励类型无效：{id}")))?;
    Ok(RewardBundle::new(id, count, item_type))
}

fn flat_expiries(config: Record<'_>) -> Value {
    let expiries = config.records("ApSupplyOutOfDateDict")
        .filter_map(|row| Some((row.str("Key")?.to_owned(), Value::from(row.i64("Value")?))));
    Value::Object(expiries.collect())
}

struct PreparedCheckin<'a, C> {
    id: &'a str,
    family: &'a str,
    config: C,
    activity: Map<String, Value>,
}

impl<C> PreparedCheckin<'_, C> {
    fn take_day(&mut self, index: usize, closed: &str) -> RuleResult<bool> {
        let slot = self.activity.get_mut("history").and_then(|history| history.get_mut(index));
        HISTORY.take(slot, closed)
    }

    fn save(self, state: &mut PlayerState) -> RuleResult {
        write_activity(state, self.family, self.id, self.activity)
    }
}

fn write_activity(
    state: &mut PlayerState,
    family: &str,
    activity_id: &str,
    activity: Map<String, Value>,
) -> RuleResult {
    state.set_value(&["activity", family, activity_id], Value::Object(activity))?;
    Ok(())
}

fn activity_state(
    state: &mut PlayerState,
    family: &str,
    activity_id: &str,
) -> RuleResult<Map<String, Value>> {
    state_object(state.get(&["activity", family, activity_id]), family)
}

fn advance_history(
    activity: &mut Map<String, Value>,
    now: i64,
    max: usize,
    end: i64,
) -> RuleResult<usize> {
    let mut history = match activity.remove("history") {
        None => Vec::new(),
        Some(Value::Array(history)) => history,
        Some(_) => return Err(RuleError::internal("活动签到 history 无效")),
    };
    let last = activity.field_i64("lastTs").unwrap_or(0);
    let last_day = game_day_key(last);
    let today = game_day_key(now);
    RuleError::reject_if(last_day > today, "当前游戏日早于存档中的签到时间")?;
    if now <= end && today > last_day {
        if history.len() < max {
            history.push(Value::from(1));
        }
        activity.insert(
            "lastTs".into(),
            Value::from(latest_game_day_start(now)),
        );
    }
    let count = history.len().min(max);
    activity.insert("history".into(), Value::Array(history));
    Ok(count)
}

fn checkin_detail<'a>(package: &'a Package, family: &str, id: &str) -> RuleResult<Record<'a>> {
    let field = if family == "CHECKIN_ONLY" {
        "DefaultCheckinData"
    } else {
        "AllPlayerCheckinData"
    };
    detail(package, field, id).ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少签到配置")))
}

fn static_history<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    family: &'a str,
    id: &'a str,
    end: i64,
) -> RuleResult<PreparedCheckin<'a, Record<'a>>> {
    let config = checkin_detail(package, family, id)?;
    let list = config.list("CheckInList")
        .ok_or_else(|| RuleError::internal(format!("活动 {id} 缺少签到档位")))?;
    let mut activity = activity_state(state, family, id)?;
    advance_history(&mut activity, now, list.len(), end)?;
    if let Some(initial) = config
        .table("DynCheckInData")
        .and_then(|data| data.str("InitOption"))
    {
        activity
            .entry("dynOpt")
            .or_insert_with(|| serde_json::json!([initial]));
    }
    Ok(PreparedCheckin { id, family, config, activity })
}

fn dynamic_option<'a>(
    config: Record<'a>,
    activity: &mut Map<String, Value>,
    day: i64,
    option: Option<&str>,
) -> RuleResult<Option<(Record<'a>, String)>> {
    let config = some_or!(config.table("DynCheckInData"), return Ok(None));
    let options = activity.get_mut("dynOpt").and_then(Value::as_array_mut)
        .or_internal("动态签到缺少选项历史")?;
    let previous = options.last().and_then(Value::as_str).unwrap_or_default();
    let question = config.records("DynCheckInDict")
        .filter_map(|row| row.table("Value"))
        .find(|value| value.i64("ShowDay") == Some(day) && value.str("PreOption") == Some(previous));
    let Some(question) = question else {
        RuleError::reject_if(option.is_some(), "该档位没有可用的动态选项")?;
        return Ok(None);
    };
    let choices = question.list("OptionList").or_internal("签到选项列表缺失")?;
    let option = option
        .or_else(|| (choices.len() == 1).then(|| choices.str(0)).flatten())
        .filter(|option| (0..choices.len()).any(|i| choices.str(i) == Some(*option)))
        .or_bad_request("动态签到选项与已选路线不符")?;
    options.push(Value::from(option));
    Ok(Some((config, option.to_owned())))
}

fn checkin_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    family: &str,
    index: i64,
    option: Option<&str>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, family)?;
    let (_, end) = checkin_window(package, id, now)?;
    let mut checkin = static_history(state, package, now, family, id, end)?;
    let config = checkin.config;
    if !checkin.take_day(index as usize, "该签到档位尚未开放")? {
        checkin.save(state)?;
        return Ok(response_checkin(&[]));
    }
    let daily = dict_int_entry(config, "CheckInList", index)
        .and_then(|row| row.table("Value")).or_bad_request("签到档位不存在")?;
    let dynamic = dynamic_option(config, &mut checkin.activity, index, option)?;
    let rewards = if daily.bool("IsDynItem") == Some(true) {
        let (dynamic, option) = dynamic.or_bad_request("该签到档位需要选择动态选项")?;
        let rows = dynamic.records("DynItemDict")
            .find_map(|row| {
                row.str("Key")?.eq_ignore_ascii_case(&option).then(|| row.list("Value"))?
            }).or_internal("动态签到奖励配置缺失")?;
        reward_list(package, rows)?
    } else {
        rewards_from_record(package, daily, "ItemList")?
    };
    let items = event.grant_login(state, &rewards, Some(config))?;
    state.record_rule("领取已开放的活动签到档位");
    checkin.save(state)?;
    Ok(Map::from_iter([
        ("items".into(), items),
        ("result".into(), Value::from(0)),
    ]))
}

fn login_claim(
    state: &mut PlayerState,
    event: Event<'_>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, "LOGIN_ONLY")?;
    activity_window(package, id, now)?;
    if state.get_i64(&["activity", "LOGIN_ONLY", id, "reward"]) == Some(0) {
        return Ok(response_field("reward", &[]));
    }
    let config = detail(package, "DefaultLoginData", id)
        .ok_or_else(|| RuleError::bad_request(format!("活动 {id} 没有登录奖励配置")))?;
    let rewards = rewards_from_record(package, config, "ItemList")?;
    let items = event.grant(state, &rewards, Some(&flat_expiries(config)))?;
    state.set_i64(&["activity", "LOGIN_ONLY", id, "reward"], 0)?;
    Ok(response_field("reward", &items))
}

fn switch_released(releases: Option<&BTreeMap<String, i64>>, reward_id: &str, now: i64) -> bool {
    releases
        .and_then(|rows| rows.get(reward_id))
        .is_some_and(|ts| *ts > 0 && *ts <= now)
}

fn refresh_switch(
    state: &mut PlayerState,
    config: Record<'_>,
    id: &str,
    now: i64,
    releases: Option<&BTreeMap<String, i64>>,
) -> RuleResult {
    let list = config.list("Rewards").or_internal("开关签到奖励配置缺失")?;
    let mut activity = activity_state(state, "SWITCH_ONLY", id)?;
    let mut flags = state_object(activity.remove("rewards"), "开关签到奖励状态")?;
    for index in 0..list.len() {
        let reward_id = list
            .table(index).and_then(|row| row.str("Key")).or_internal("开关签到奖励 ID 缺失")?;
        let old = activity.remove(reward_id).and_then(|value| value.as_i64());
        let flag = flags.entry(reward_id).or_insert(Value::Null);
        if flag.as_i64().is_none() {
            *flag = Value::from(match old {
                Some(0) => 2,
                Some(1) => 1,
                _ => 0,
            });
        }
        if flag.as_i64() == Some(0) && switch_released(releases, reward_id, now) {
            *flag = Value::from(1);
        }
    }
    activity.insert("rewards".into(), Value::Object(flags));
    write_activity(state, "SWITCH_ONLY", id, activity)
}

fn switch_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    reward_id: &str,
    releases: Option<&BTreeMap<String, i64>>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, "SWITCH_ONLY")?;
    activity_window(package, id, now)?;
    let config = detail(package, "SwitchCheckinData", id)
        .ok_or_else(|| RuleError::bad_request(format!("活动 {id} 没有开关签到配置")))?;
    let list = config.list("Rewards")
        .and_then(|list| list.find_by_str("Key", reward_id))
        .and_then(|row| row.list("Value")).or_bad_request("开关签到奖励不存在")?;
    let path = ["activity", "SWITCH_ONLY", id, "rewards", reward_id];
    refresh_switch(state, config, id, now, releases)?;
    if !SWITCH.check(state.get_i64(&path), "开关签到奖励尚未开放")? {
        return Ok(response_field("items", &[]));
    }
    let rewards = reward_list(package, list)?;
    let items = event.grant(state, &rewards, Some(&flat_expiries(config)))?;
    state.set_i64(&path, SWITCH.claimed)?;
    state.record_rule("领取已解锁的开关签到奖励");
    Ok(response_field("items", &items))
}

fn access_state(
    state: &mut PlayerState,
    now: i64,
    id: &str,
    end: i64,
    config: &Value,
) -> RuleResult<(Map<String, Value>, Option<i64>)> {
    let max = config.field_i64("dayCount")
        .or_else(|| config["constData"]["dayCount"].as_i64())
        .filter(|days| (1..=MAX_CHECKIN_INDEX).contains(days)).or_internal("解锁日签天数配置无效")?;
    let mut activity = activity_state(state, "CHECKIN_ACCESS", id)?;
    let last = activity.entry("lastTs").or_insert(Value::from(0)).as_i64()
        .or_internal("解锁日签上次签到时间无效")?;
    let count = activity.entry("rewardsCount").or_insert(Value::from(0)).as_i64()
        .or_internal("解锁日签领奖次数无效")?;
    let ready = now <= end && game_day_key(now) > game_day_key(last) && count < max;
    activity.insert("currentStatus".into(), Value::from(i64::from(ready)));
    Ok((activity, ready.then_some(count)))
}

fn checkin_access_claim(
    state: &mut PlayerState,
    event: Event<'_>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, "CHECKIN_ACCESS")?;
    let (_, end) = checkin_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let (mut activity, count) = access_state(state, now, id, end, &config)?;
    let Some(count) = count else {
        write_activity(state, "CHECKIN_ACCESS", id, activity)?;
        return Ok(response_field("items", &[]));
    };
    let rewards = json_rewards(package, required_field(&config, "rewardItemPerDay")?)?;
    let items = event.grant(state, &rewards, config.get("apSupplyOutOfDateDict"))?;
    activity.insert("rewardsCount".into(), Value::from(count + 1));
    activity.insert("currentStatus".into(), Value::from(0));
    activity.insert(
        "lastTs".into(),
        Value::from(latest_game_day_start(now)),
    );
    write_activity(state, "CHECKIN_ACCESS", id, activity)?;
    Ok(response_field("items", &items))
}

fn activity_row_type<'a>(package: &'a Package, row: Record<'_>) -> Option<&'a str> {
    package.enum_name(ACTIVITY_ENUM, row.i64("Type")?)
}

pub fn needs_status_refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    switch_releases: &SwitchReleases,
) -> bool {
    avg_only::needs_refresh(state, package, now)
        || april_fool::needs_refresh(state, package, now)
        || active_switches(package, now).any(|(id, config)| {
            let path = ["activity", "SWITCH_ONLY", id, "rewards"];
            let Some(flags) = state.object_row(&path).filter(|row| row.is_object()) else {
                return true;
            };
            let releases = switch_releases.get(id);
            config.list("Rewards").is_some_and(|list| {
                (0..list.len()).any(|index| {
                    let reward_id = some_or!(list.table(index).and_then(|row| row.str("Key")), return false);
                    match flags.get_i64(reward_id) {
                        Some(0) => switch_released(releases, reward_id, now),
                        Some(_) => false,
                        None => true,
                    }
                })
            })
        })
}

pub fn refresh_status(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    switch_releases: &SwitchReleases,
) -> RuleResult {
    avg_only::refresh(state, package, now)?;
    april_fool::refresh(state, package, now)?;
    for (id, config) in active_switches(package, now) {
        if let Err(error) = refresh_switch(state, config, id, now, switch_releases.get(id)) {
            tracing::warn!(activity_id = id, %error, "refresh switch activity failed");
        }
    }
    Ok(())
}

struct LoginWindow {
    index: usize,
    start: i64,
    end: i64,
    reward_end: i64,
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    totals: impl Fn(&str) -> Option<BTreeMap<String, i64>>,
    switch_releases: &SwitchReleases,
) -> RuleResult {
    refresh_status(state, package, now, switch_releases)?;
    let root = some_or!(package.root(TABLE), return Ok(()));
    let rows = some_or!(root.list("BasicInfo"), return Ok(()));
    // 保留内容包顺序和重复行，时间判定仍使用本次请求的业务时间。
    let windows = package.cached_projection(|| {
        (0..rows.len()).map(|index| {
            let row = rows.table(index).and_then(|entry| entry.table("Value"))
                .or_internal("活动基础配置条目无效")?;
            let start = row.require_i64("StartTime")?;
            let end = row.require_i64("EndTime")?;
            let reward_end = row.require_i64("RewardEndTime")?.max(end);
            Ok(LoginWindow { index, start, end, reward_end })
        }).collect::<RuleResult<Vec<_>>>()
    });
    let windows = windows.as_ref().as_ref().map_err(Clone::clone)?;
    for &LoginWindow { index, start, end, reward_end } in windows.iter() {
        if start <= 0 || now < start || now > reward_end {
            continue;
        }
        let row = rows.table(index).and_then(|row| row.table("Value"))
            .or_internal("活动基础配置条目无效")?;
        let id = row.require_str("Id")?;
        let result = match activity_row_type(package, row) {
            Some("LOGIN_ONLY") => {
                let path = ["activity", "LOGIN_ONLY", id, "reward"];
                if !state.contains(&path) {
                    state.set_i64(&path, 1)?;
                }
                Ok(())
            }
            Some(family @ ("CHECKIN_ONLY" | "CHECKIN_ALL_PLAYER")) => {
                static_history(state, package, now, family, id, end)
                    .and_then(|checkin| checkin.save(state))
                    .and_then(|_| {
                        if family == "CHECKIN_ALL_PLAYER" {
                            all_player::sync(state, Event { package, now, id }, totals(id).as_ref(), all_player::Sync)?;
                        }
                        Ok(())
                    })
            }
            Some("CHECKIN_ACCESS") => require_dyn_act_config(package, id)
                .and_then(|config| access_state(state, now, id, end, &config))
                .and_then(|(activity, _)| write_activity(state, "CHECKIN_ACCESS", id, activity)),
            Some("CHECKIN_VIDEO") => video_bless::video(state, Event { package, now, id })
                .and_then(|checkin| checkin.save(state)),
            Some("BLESS_ONLY") => video_bless::bless(state, Event { package, now, id })
                .and_then(|checkin| checkin.save(state)),
            Some("CHECKIN_VS") => versus::prepare(state, Event { package, now, id }, totals(id).as_ref())
                .and_then(|checkin| checkin.save(state)),
            Some("PRAY_ONLY") if now <= end => login_variants::refresh_pray(state, package, now, id),
            Some("GRID_GACHA") if now <= end => {
                grid_gacha::refresh(state, package, now, id, grid_gacha::Version::Original)
            }
            Some("GRID_GACHA_V2") if now <= end => {
                grid_gacha::refresh(state, package, now, id, grid_gacha::Version::V2)
            }
            Some("UNIQUE_ONLY") => login_variants::refresh_unique(state, package, now, id),
            Some("REWARD_ONLY") => special::refresh_reward_only(state, id),
            Some(year5::TYPE) => year5::refresh(state, id),
            Some("FLIP_ONLY") => flip_only::refresh(state, package, id, now, now <= end),
            _ => continue,
        };
        if let Err(error) = result {
            tracing::warn!(activity_id = id, %error, "refresh login activity failed");
        }
    }
    year5::open_chapter(state, package, now)?;
    Ok(())
}

fn activity_seed(state: &mut PlayerState, activity_id: &str, salt: u64) -> u64 {
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    uid.bytes()
        .chain(activity_id.bytes())
        .fold(0xcbf2_9ce4_8422_2325_u64 ^ salt, |seed, byte| {
            (seed ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
}
