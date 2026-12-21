use dtnext_data::{List, Package, Record};
use dtnext_rules_core::favor::{FAVOR_CLASS, FAVOR_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::{GrantedItem, RuleError};

pub const CHECKIN_TABLE: &str = "checkin_table";
pub const CHECKIN_ROOT_CLASS: &str = "clz_Torappu_CheckInTable";
pub use dtnext_rules_core::tables::{OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS};
pub const CHECKIN_GROUPS: &str = "Groups";
pub const CHECKIN_MONTHLY_SUB: &str = "MonthlySubItem";
pub use dtnext_rules_core::tables::HANDBOOK_TABLE as HANDBOOK_INFO_TABLE;
pub const TEAM_MISSION_CONTAINER: &str = "TeamMissionList";
pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTERS_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;

fn current_group(package: &Package, now: i64) -> Option<(String, Record<'_>)> {
    package.keys(CHECKIN_TABLE, CHECKIN_GROUPS)?.into_iter().find_map(|key| {
        let record = package.record(CHECKIN_TABLE, CHECKIN_GROUPS, &key)?;
        let start = record.i64("SignStartTime")?;
        let end = record.i64("SignEndTime")?;
        (start > 0 && (start..=end).contains(&now)).then_some((key, record))
    })
}

fn checkin_rewards(
    package: &Package,
    list: Option<List<'_>>,
    source: &str,
) -> Result<Vec<RewardBundle>, RuleError> {
    let list = list.filter(|list| !list.is_empty())
        .ok_or_else(|| RuleError::internal(format!("{source}奖励配置缺失")))?;
    RewardBundle::try_from_list(package, list)
        .map_err(|_| RuleError::internal(format!("{source}奖励配置无效")))
}

fn claim_record<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, RuleError> {
    map.entry(key).or_insert_with(|| Value::Object(Map::new())).as_object_mut()
        .ok_or_else(|| RuleError::internal(format!("领取记录 {key} 必须是对象")))
}

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["checkIn"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

const REFRESH_DAY: &[&str] = &["checkIn", "refreshDay"];

pub(crate) fn refresh_day(state: &mut PlayerState) -> Option<i64> {
    ext_get_i64(state, REFRESH_DAY)
}

fn commit_day(
    state: &mut PlayerState,
    mut prepared: PlayerState,
    map: Map<String, Value>,
    day: i64,
) -> Result<(), RuleError> {
    prepared.set_value(&["checkIn"], Value::Object(map))?;
    ext_set_i64(&mut prepared, REFRESH_DAY, day)?;
    *state = prepared;
    Ok(())
}

fn int_of(map: &Map<String, Value>, key: &str) -> i64 {
    map.get(key)
        .and_then(|value| value.as_i64().or_else(|| value.as_bool().map(i64::from)))
        .unwrap_or(0)
}

fn set_int(map: &mut Map<String, Value>, key: &str, value: i64) {
    map.insert(key.to_string(), Value::from(value));
}

pub(crate) fn subscription_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<RewardBundle>, RuleError> {
    let start = state
        .get_i64(&["status", "monthlySubscriptionStartTime"])
        .unwrap_or(0);
    let end = state
        .get_i64(&["status", "monthlySubscriptionEndTime"])
        .unwrap_or(0);
    if start <= 0 || end <= 0 || now < start || now > end {
        return Ok(Vec::new());
    }
    let root = package
        .root_record(CHECKIN_TABLE, CHECKIN_ROOT_CLASS)
        .ok_or_else(|| RuleError::internal("签到内容缺少月卡配置"))?;
    let current_id = root
        .str("CurrentMonthlySubId")
        .ok_or_else(|| RuleError::internal("签到内容缺少当前月卡档位"))?;
    // 过期内容包不能回退到最后一档，否则仍会发出月卡奖励。
    let groups = package
        .record_list(CHECKIN_TABLE, CHECKIN_MONTHLY_SUB, current_id)
        .ok_or_else(|| RuleError::internal("签到内容缺少月卡奖励列表"))?;
    for group in groups.records() {
        let start = group.i64("StartTime").unwrap_or(0);
        let end = group.i64("EndTime").unwrap_or(0);
        if (start..=end).contains(&now) {
            return checkin_rewards(package, group.list("Items"), "当前月卡");
        }
    }
    Err(RuleError::internal("签到内容未覆盖当前月卡奖励时间窗"))
}

#[derive(Debug, Default)]
pub struct CheckInOutcome {
    pub sign_in: Vec<GrantedItem>,
    pub subscription: Vec<GrantedItem>,
    pub changed: bool,
}

fn prepare_day(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
) -> Result<(Map<String, Value>, i64, bool), RuleError> {
    let mut map = read_partition(state);
    let stored_day = refresh_day(state);
    let day = crate::reset::game_day_key(now);
    if stored_day.is_some_and(|stored| stored > day) {
        return Err(RuleError::bad_request("签到时间早于已记录的游戏日"));
    }
    let stored_group = map.get("checkInGroupId").and_then(Value::as_str);
    let new_group = stored_group != Some(group_id);
    if new_group {
        // 防止时钟回拨后重复领取上个月的奖励。
        if stored_group
            .and_then(|id| package.record(CHECKIN_TABLE, CHECKIN_GROUPS, id))
            .and_then(|record| record.i64("SignStartTime"))
            .is_some_and(|start| start > now)
        {
            return Err(RuleError::bad_request("签到时间早于存档中的签到组"));
        }
        map.insert("checkInGroupId".to_string(), Value::String(group_id.into()));
        map.insert("checkInHistory".to_string(), Value::Array(Vec::new()));
        set_int(&mut map, "checkInRewardIndex", 0);
        set_int(&mut map, "canCheckIn", 1);
    } else if stored_day.is_some_and(|stored| stored < day) && int_of(&map, "canCheckIn") != 1 {
        // 未领取的档位保留；跨越多个游戏日也只推进下一档，不补签漏掉的日子。
        set_int(&mut map, "canCheckIn", 1);
        let next = int_of(&map, "checkInRewardIndex").saturating_add(1).max(0);
        set_int(&mut map, "checkInRewardIndex", next);
    }
    Ok((map, day, new_group || stored_day != Some(day)))
}

pub fn refresh_daily(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some((group_id, _)) = current_group(package, now) else {
        return Ok(());
    };
    // 时钟倒流时保留已投影的状态，照常允许客户端同步其他分区。
    let Ok((map, day, changed)) = prepare_day(state, package, now, &group_id) else {
        return Ok(());
    };
    if changed {
        let prepared = state.fork();
        commit_day(state, prepared, map, day)?;
    }
    Ok(())
}

pub fn check_in(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<CheckInOutcome, RuleError> {
    let (group_id, group) = current_group(package, now)
        .ok_or_else(|| RuleError::internal("签到内容未覆盖当前时间，请更新内容包"))?;
    let (mut map, day, changed) = prepare_day(state, package, now, &group_id)?;

    if int_of(&map, "canCheckIn") != 1 {
        if changed {
            let prepared = state.fork();
            commit_day(state, prepared, map, day)?;
        }
        return Ok(CheckInOutcome {
            changed,
            ..CheckInOutcome::default()
        });
    }

    let index = int_of(&map, "checkInRewardIndex");
    let reward = usize::try_from(index).ok()
        .and_then(|index| group.list("Items")?.table(index))
        .and_then(|item| {
            let id = item.str("ItemId").filter(|id| !id.is_empty())?;
            let count = item.i64("Count").filter(|count| *count > 0)?;
            let ty = package.enum_name(ITEM_TYPE_ENUM, item.i64("ItemType")?).filter(|ty| *ty != "NONE")?;
            Some(RewardBundle::new(id, count, ty))
        })
        .ok_or_else(|| RuleError::internal("签到奖励档位无效"))?;
    let subscription = subscription_rewards(state, package, now)?;
    let show_count = int_of(&map, "showCount").max(0).saturating_add(1);
    set_int(&mut map, "showCount", show_count);
    set_int(&mut map, "checkInRewardIndex", index);
    set_int(&mut map, "canCheckIn", 0);
    map.entry("checkInHistory").or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut().ok_or_else(|| RuleError::internal("签到历史必须是数组"))?
        .push(Value::from(0));

    let mut prepared = state.fork();
    let sign_in = crate::grant_rewards(&mut prepared, Some(package), now, &[reward])?;
    if sign_in.is_empty() {
        return Err(RuleError::internal("签到奖励未实际发放"));
    }
    let subscription_items = crate::grant_rewards(&mut prepared, Some(package), now, &subscription)?;
    crate::retro_refresh::claim_on_checkin(&mut prepared, package, now)?;
    commit_day(state, prepared, map, day)?;
    Ok(CheckInOutcome {
        sign_in,
        subscription: subscription_items,
        changed: true,
    })
}

pub fn long_term_check_in_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let group_id = group_id.trim();
    if group_id.is_empty() {
        return Err(RuleError::bad_request("缺少累计签到档位"));
    }
    let Some(data) = package.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS)
        .and_then(|root| root.table("LongTermCheckInData"))
    else {
        return Ok(Vec::new());
    };
    let Some(group) = data.list("GroupList").and_then(|groups| groups.find_by_str("GroupId", group_id))
    else {
        return Ok(Vec::new());
    };
    let starts = [data.table("ConstData").and_then(|row| row.i64("StartTs")), group.i64("StartTs")];
    if starts.into_iter().flatten().any(|start| start > 0 && now < start) {
        return Ok(Vec::new());
    }
    let need_level = group.i64("Level").unwrap_or(0).max(0);
    let need_days = group.i64("Days").unwrap_or(0).max(0);
    let level = state.get_i64(&["status", "level"]).unwrap_or(1);
    let mut map = read_partition(state);
    if level < need_level || int_of(&map, "showCount").max(0) < need_days {
        return Ok(Vec::new());
    }
    let record = claim_record(&mut map, "longTermRecvRecord")?;
    if record.contains_key(group_id) {
        return Ok(Vec::new());
    }
    let rewards = checkin_rewards(package, group.list("RewardList"), "累计签到")?;
    let mut prepared = state.fork();
    let items = crate::grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Err(RuleError::internal("累计签到奖励未实际发放"));
    }
    record.insert(group_id.to_string(), Value::from(1));
    prepared.set_value(&["checkIn"], Value::Object(map))?;
    *state = prepared;
    Ok(items)
}

pub fn team_collection_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(mission) = package.record(HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER, reward_id)
    else {
        return Ok(Vec::new());
    };
    let need = mission.i64("FavorPoint")
        .ok_or_else(|| RuleError::internal("团队收集任务缺少信赖要求"))?;
    let power_id = mission.str("PowerId").filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("团队收集任务缺少阵营"))?;
    let item = mission.table("Item").ok_or_else(|| RuleError::internal("团队收集奖励配置缺失"))?;
    let reward = RewardBundle::try_from_record(package, item, |id| !id.is_empty())
        .map_err(|_| RuleError::internal("团队收集奖励配置无效"))?;

    let mut collection = match state.get(&["collectionReward"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let team = claim_record(&mut collection, "team")?;
    if team.contains_key(reward_id) {
        return Ok(Vec::new());
    }

    let total = favor_total(state, package, power_id);
    if total < need {
        return Ok(Vec::new());
    }

    let mut prepared = state.fork();
    let items = crate::grant_rewards(&mut prepared, Some(package), now, &[reward])?;
    if items.is_empty() {
        return Err(RuleError::internal("团队收集奖励未实际发放"));
    }
    team.insert(reward_id.to_string(), Value::from(1));
    prepared.set_value(&["collectionReward"], Value::Object(collection))?;
    *state = prepared;
    Ok(items)
}

// PC 按显示信赖百分比累加。TraverseCharForceId 只排除 HandbookDict.IsLimited 模板，不能合并整个 SpCharGroups。
fn favor_total(state: &mut PlayerState, package: &Package, power_id: &str) -> i64 {
    let Some(chars) = state.object_rows(&["troop", "chars"]) else {
        return 0;
    };
    let Some(favor) = package.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    let thresholds: Vec<_> = favor.records("FavorFrames").filter_map(|frame| {
        let data = frame.table("Data")?;
        Some((data.i64("FavorPoint")?, data.i64("Percent")?))
    }).collect();
    let mut best = std::collections::BTreeMap::<String, i64>::new();
    for (_, row) in chars {
        let Some(char_id) = row.get_str("charId").map(|id| id.into_owned()) else {
            continue;
        };
        let favor = row.get_f64("favorPoint").unwrap_or(0.0).max(0.0).floor() as i64;
        best.entry(char_id)
            .and_modify(|value| *value = (*value).max(favor))
            .or_insert(favor);
    }
    let mut total = 0;
    for (char_id, favor) in best {
        if belongs_to_power(package, &char_id, power_id) {
            let percent = thresholds
                .iter()
                .filter(|(point, _)| *point <= favor)
                .map(|(_, percent)| *percent)
                .max()
                .unwrap_or(0);
            total += percent;
        }
    }
    total
}

fn belongs_to_power(package: &Package, char_id: &str, power_id: &str) -> bool {
    let Some(handbook) = package.record(HANDBOOK_INFO_TABLE, "HandbookDict", char_id) else {
        return false;
    };
    if handbook.bool("IsLimited").unwrap_or(false) {
        return false;
    }
    let Some(record) = package.record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id) else {
        return false;
    };
    let matches = |power: Record<'_>| {
        ["NationId", "GroupId", "TeamId"].into_iter().any(|field| power.str(field) == Some(power_id))
    };
    matches(record) || record.table("MainPower").is_some_and(matches)
}
