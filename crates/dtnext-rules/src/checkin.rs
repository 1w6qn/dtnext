//! 每日签到（/user/checkIn）与团队收集奖励（/user/receiveTeamCollectionReward）。
//!
//! 签到按官方内容包的生效组及 04:00（UTC+8）游戏日惰性刷新；独立刷新锚放在
//! 隐藏分区 dnExt.checkIn，旧 checkInRefreshDay 在首次成功请求时迁移。
//! 团队收集门槛使用 favor_table 换算后的信赖百分比，与 PC 客户端
//! HandBookV2MissionTrackPoint._RefreshFavorSumMap 的 FavorData.Percent 累加口径一致。

/// 旧 WAL 使用原规则重放，避免升级后用新规则重新解释已提交的签到与团队奖励。
pub mod legacy;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::{grant_rewards, item_type_name, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const CHECKIN_TABLE: &str = "checkin_table";
pub const CHECKIN_ROOT_CLASS: &str = "clz_Torappu_CheckInTable";
pub const OPEN_SERVER_TABLE: &str = "open_server_table";
pub const OPEN_SERVER_ROOT_CLASS: &str = "clz_Torappu_OpenServerSchedule";
pub const CHECKIN_GROUPS: &str = "Groups";
pub const CHECKIN_MONTHLY_SUB: &str = "MonthlySubItem";
pub const HANDBOOK_INFO_TABLE: &str = "handbook_info_table";
pub const TEAM_MISSION_CONTAINER: &str = "TeamMissionList";
pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARACTERS_CONTAINER: &str = "Characters";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

/// 每日刷新边界：官方 04:00（UTC+8）→ epoch UTC 20:00，即 now + 4h 的 UTC 日界。
pub const DAILY_REFRESH_OFFSET_SECS: i64 = 4 * 3600;

fn current_group(package: &Package, now: i64) -> Option<(String, Record<'_>)> {
    let keys = package.keys(CHECKIN_TABLE, CHECKIN_GROUPS)?;
    for key in keys {
        let Some(record) = package.record(CHECKIN_TABLE, CHECKIN_GROUPS, &key) else {
            continue;
        };
        let start = record.i64("SignStartTime").unwrap_or(0);
        let end = record.i64("SignEndTime").unwrap_or(0);
        if start > 0 && end > 0 && start <= now && now <= end {
            return Some((key, record));
        }
    }
    None
}

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["checkIn"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

fn write_partition(state: &mut PlayerState, map: &Map<String, Value>) -> Result<(), RuleError> {
    state.set_value(&["checkIn"], Value::Object(map.clone()))?;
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

/// 月卡订阅奖励；状态有效期和内容档位有效期必须同时覆盖 now。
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
    // MonthlySubItem 是 dict<string, list<MonthlyDailyBonusGroup>>，不允许在时间窗外
    // 回退最后一档，否则过期内容包仍可能发出错误的月卡奖励。
    let groups = package
        .record_list(CHECKIN_TABLE, CHECKIN_MONTHLY_SUB, current_id)
        .ok_or_else(|| RuleError::internal("签到内容缺少月卡奖励列表"))?;
    for index in 0..groups.len() {
        let Some(group) = groups.table(index) else {
            continue;
        };
        let start = group.i64("StartTime").unwrap_or(0);
        let end = group.i64("EndTime").unwrap_or(0);
        if start <= now && now <= end {
            let rewards = group
                .list("Items")
                .map(|items| RewardBundle::from_list(package, items))
                .unwrap_or_default();
            if rewards.is_empty()
                || rewards
                    .iter()
                    .any(|reward| reward.id.is_empty() || reward.count <= 0)
            {
                return Err(RuleError::internal("当前月卡奖励配置无效"));
            }
            return Ok(rewards);
        }
    }
    Err(RuleError::internal("签到内容未覆盖当前月卡奖励时间窗"))
}

/// 签到结果（响应里 signInRewards / subscriptionRewards 两个数组）。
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
    let legacy_marker = map.remove("checkInRefreshDay");
    let legacy_day = legacy_marker.as_ref().and_then(Value::as_i64);
    let stored_day = ext_get_i64(state, &["checkIn", "refreshDay"]).or(legacy_day);
    let day = now
        .saturating_add(DAILY_REFRESH_OFFSET_SECS)
        .div_euclid(86400);
    if stored_day.is_some_and(|stored| stored > day) {
        return Err(RuleError::bad_request("签到时间早于已记录的游戏日"));
    }
    let mut changed = legacy_marker.is_some() || stored_day != Some(day);
    let stored_group = map
        .get("checkInGroupId")
        .and_then(Value::as_str)
        .unwrap_or("");
    if stored_group != group_id {
        // 旧档可能尚无本服刷新锚；也不能让未来签到组在时钟回拨后重新领取旧月。
        if package
            .record(CHECKIN_TABLE, CHECKIN_GROUPS, stored_group)
            .and_then(|record| record.i64("SignStartTime"))
            .is_some_and(|start| start > now)
        {
            return Err(RuleError::bad_request("签到时间早于存档中的签到组"));
        }
        map.insert("checkInGroupId".to_string(), Value::String(group_id.into()));
        map.insert("checkInHistory".to_string(), Value::Array(Vec::new()));
        set_int(&mut map, "checkInRewardIndex", 0);
        set_int(&mut map, "canCheckIn", 1);
        changed = true;
    } else if stored_day.is_some_and(|stored| stored < day) && int_of(&map, "canCheckIn") != 1 {
        // 未领取的档位保留；跨越多个游戏日也只推进下一档，不补签漏掉的日子。
        set_int(&mut map, "canCheckIn", 1);
        let next = int_of(&map, "checkInRewardIndex").saturating_add(1).max(0);
        set_int(&mut map, "checkInRewardIndex", next);
        changed = true;
    }
    Ok((map, day, changed))
}

/// 同步大厅时开放当天的签到档位，奖励仍由 /user/checkIn 结算。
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
        let mut prepared = state.fork();
        write_partition(&mut prepared, &map)?;
        ext_set_i64(&mut prepared, &["checkIn", "refreshDay"], day)?;
        *state = prepared;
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
            let mut prepared = state.fork();
            write_partition(&mut prepared, &map)?;
            ext_set_i64(&mut prepared, &["checkIn", "refreshDay"], day)?;
            *state = prepared;
        }
        return Ok(CheckInOutcome {
            changed,
            ..CheckInOutcome::default()
        });
    }

    // 修复旧版月切遗留的 -1，但不把越界进度钳到最后一档重复发奖。
    let index = int_of(&map, "checkInRewardIndex").max(0);
    let item = usize::try_from(index)
        .ok()
        .and_then(|index| group.list("Items")?.table(index))
        .filter(|item| item.str("ItemId").is_some_and(|id| !id.is_empty()))
        .filter(|item| item.i64("Count").is_some_and(|count| count > 0))
        .ok_or_else(|| RuleError::internal("签到奖励档位无效"))?;
    let reward = RewardBundle {
        id: item.str("ItemId").unwrap_or_default().to_string(),
        count: item.i64("Count").unwrap_or_default(),
        item_type: item_type_name(package, item.i64("ItemType").unwrap_or_default()),
    };
    let subscription = subscription_rewards(state, package, now)?;
    // 累计签到天数（长期签到进度）：每次真正完成签到 +1，与 checkInRewardIndex 分开保存。
    let show_count = int_of(&map, "showCount").max(0).saturating_add(1);
    set_int(&mut map, "showCount", show_count);
    set_int(&mut map, "checkInRewardIndex", index);
    set_int(&mut map, "canCheckIn", 0);
    match map.get_mut("checkInHistory").and_then(Value::as_array_mut) {
        Some(history) => history.push(Value::from(0)),
        None => {
            map.insert(
                "checkInHistory".to_string(),
                Value::Array(vec![Value::from(0)]),
            );
        }
    }

    // 奖励、领取记录和刷新锚在同一准备态提交；直接调用规则时也不留下部分发奖。
    let mut prepared = state.fork();
    let sign_in = grant_rewards(&mut prepared, Some(package), now, &[reward])?;
    if sign_in.is_empty() {
        return Err(RuleError::internal("签到奖励未实际发放"));
    }
    let subscription_items = grant_rewards(&mut prepared, Some(package), now, &subscription)?;
    // 只在本次真正完成签到时领取本周事相结晶，与签到奖励和记录一起原子提交。
    crate::retro_refresh::claim_on_checkin(&mut prepared, package, now)?;
    write_partition(&mut prepared, &map)?;
    ext_set_i64(&mut prepared, &["checkIn", "refreshDay"], day)?;
    *state = prepared;
    Ok(CheckInOutcome {
        sign_in,
        subscription: subscription_items,
        changed: true,
    })
}

/// 累计签到奖励（`/user/recvLongTermCheckInReward`）。
///
/// 档位来自 `open_server_table.LongTermCheckInData.GroupList`：要求活动已开启
/// （`ConstData.StartTs` 与档位自身 `StartTs` 均不晚于 now）、博士等级达到
/// `Level`、累计签到天数（`checkIn.showCount`）达到 `Days`，且
/// `checkIn.longTermRecvRecord` 未记录该档位。奖励与领取记录在同一准备态提交。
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
    let Some(root) = package.root_record(OPEN_SERVER_TABLE, OPEN_SERVER_ROOT_CLASS) else {
        return Ok(Vec::new());
    };
    let Some(data) = root.table("LongTermCheckInData") else {
        return Ok(Vec::new());
    };
    if data
        .table("ConstData")
        .and_then(|consts| consts.i64("StartTs"))
        .is_some_and(|start| start > 0 && now < start)
    {
        return Ok(Vec::new());
    }
    let Some(groups) = data.list("GroupList") else {
        return Ok(Vec::new());
    };
    for index in 0..groups.len() {
        let Some(group) = groups.table(index) else {
            continue;
        };
        if group.str("GroupId") != Some(group_id) {
            continue;
        }
        if group
            .i64("StartTs")
            .is_some_and(|start| start > 0 && now < start)
        {
            return Ok(Vec::new());
        }
        let need_level = group.i64("Level").unwrap_or(0).max(0);
        let need_days = group.i64("Days").unwrap_or(0).max(0);
        let level = state.get_i64(&["status", "level"]).unwrap_or(1);
        let mut map = read_partition(state);
        if level < need_level || int_of(&map, "showCount").max(0) < need_days {
            return Ok(Vec::new());
        }
        if map
            .get("longTermRecvRecord")
            .and_then(Value::as_object)
            .is_some_and(|record| record.contains_key(group_id))
        {
            return Ok(Vec::new());
        }
        let Some(list) = group.list("RewardList") else {
            return Err(RuleError::internal("累计签到奖励配置缺失"));
        };
        let rewards = RewardBundle::from_list(package, list);
        if rewards.is_empty()
            || rewards
                .iter()
                .any(|reward| reward.id.is_empty() || reward.count <= 0)
        {
            return Err(RuleError::internal("累计签到奖励配置无效"));
        }
        let mut prepared = state.fork();
        let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
        if items.is_empty() {
            return Err(RuleError::internal("累计签到奖励未实际发放"));
        }
        let record = map
            .entry("longTermRecvRecord".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !record.is_object() {
            *record = Value::Object(Map::new());
        }
        record
            .as_object_mut()
            .expect("ensured object")
            .insert(group_id.to_string(), Value::from(1));
        write_partition(&mut prepared, &map)?;
        *state = prepared;
        return Ok(items);
    }
    Ok(Vec::new())
}

/// 团队收集奖励：势力信赖合计达标才发奖，领取记录写 collectionReward.team。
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
    let Some(need) = mission.i64("FavorPoint") else {
        return Ok(Vec::new());
    };
    let power_id = mission.str("PowerId").unwrap_or("");
    if power_id.is_empty() {
        return Ok(Vec::new());
    }
    let Some(item) = mission.table("Item") else {
        return Ok(Vec::new());
    };
    let reward = RewardBundle::from_record(package, item);
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(Vec::new());
    }

    let mut collection = match state.get(&["collectionReward"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let team = collection
        .entry("team".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !team.is_object() {
        *team = Value::Object(Map::new());
    }
    let team = team.as_object_mut().expect("ensured object");
    if team.contains_key(reward_id) {
        return Ok(Vec::new());
    }

    let total = favor_total(state, package, power_id);
    if total < need {
        return Ok(Vec::new());
    }

    let mut prepared = state.fork();
    let items = grant_rewards(&mut prepared, Some(package), now, &[reward])?;
    if items.is_empty() {
        return Err(RuleError::internal("团队收集奖励未实际发放"));
    }
    team.insert(reward_id.to_string(), Value::from(1));
    prepared.set_value(&["collectionReward"], Value::Object(collection))?;
    *state = prepared;
    Ok(items)
}

/// 某势力已收集干员的显示信赖合计，同一 charId 的重复实例只取最高信赖。
/// PC 原生 _RefreshFavorSumMap 从 FavorDB.GetFavorData(raw).percent 累加，不能累加 raw。
/// 原生 TraverseCharForceId 会排除 HandbookDict.IsLimited 模板；其它不同 charId 的
/// 异格仍逐个计数，不能按 SpCharGroups 全部合并。
fn favor_total(state: &mut PlayerState, package: &Package, power_id: &str) -> i64 {
    let Some(char_keys) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let Some(favor) = package.root_record("favor_table", "clz_Torappu_FavorTable") else {
        return 0;
    };
    let Some(frames) = favor.list("FavorFrames") else {
        return 0;
    };
    let mut thresholds = Vec::with_capacity(frames.len());
    for index in 0..frames.len() {
        let Some(data) = frames.table(index).and_then(|frame| frame.table("Data")) else {
            continue;
        };
        if let (Some(point), Some(percent)) = (data.i64("FavorPoint"), data.i64("Percent")) {
            thresholds.push((point, percent));
        }
    }
    let mut best: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for inst in char_keys {
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let favor = state
            .get_f64(&["troop", "chars", inst.as_str(), "favorPoint"])
            .unwrap_or(0.0)
            .max(0.0)
            .floor() as i64;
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
    for field in ["NationId", "GroupId", "TeamId"] {
        if record.str(field) == Some(power_id) {
            return true;
        }
    }
    if let Some(power) = record.table("MainPower") {
        for field in ["NationId", "GroupId", "TeamId"] {
            if power.str(field) == Some(power_id) {
                return true;
            }
        }
    }
    false
}
