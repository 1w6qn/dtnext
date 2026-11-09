//! 每日签到（/user/checkIn）与团队收集奖励（/user/receiveTeamCollectionReward）。
//!
//! 签到语义对齐参考实现 checkin.ts：每日刷新（官方 04:00，服务端按 day key 判定）把
//! canCheckIn 置 1 并让 checkInRewardIndex 前进；领取时按 checkInGroupId 的 Items 取
//! 当前档位奖励、写 checkInHistory，月卡生效期内追加订阅奖励。参考实现依赖事件总线
//! 的 refresh:daily/monthly；本实现改为**请求时惰性刷新**：存档里新增
//! `checkInRefreshDay`（day key）作为刷新标记（客户端对未知字段是忽略语义）。
//!
//! 团队收集奖励对齐 user/status.ts receiveTeamCollectionReward：奖励来自
//! handbook_info_table.TeamMissionList[rewardId]（PowerId/FavorPoint/Item），
//! 门槛是该势力已收集干员的信赖点数合计 ≥ FavorPoint，领取后写
//! collectionReward.team[rewardId]=1（幂等）。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const CHECKIN_TABLE: &str = "checkin_table";
pub const CHECKIN_ROOT_CLASS: &str = "clz_Torappu_CheckInTable";
pub const CHECKIN_GROUPS: &str = "Groups";
pub const CHECKIN_MONTHLY_SUB: &str = "MonthlySubItem";
pub const HANDBOOK_INFO_TABLE: &str = "handbook_info_table";
pub const TEAM_MISSION_CONTAINER: &str = "TeamMissionList";
pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARACTERS_CONTAINER: &str = "Characters";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

/// 每日刷新边界：官方 04:00（UTC+8）→ epoch UTC 20:00，即 now + 4h 的 UTC 日界。
pub const DAILY_REFRESH_OFFSET_SECS: i64 = 4 * 3600;

fn enum_type(package: &Package, ty: i64) -> String {
    package
        .enum_name(ITEM_TYPE_ENUM, ty)
        .unwrap_or("MATERIAL")
        .to_string()
}

fn bundle_of(package: &Package, bundle: Record<'_>) -> RewardBundle {
    RewardBundle {
        id: bundle.str("Id").unwrap_or("").to_string(),
        count: bundle.i64("Count").unwrap_or(0),
        item_type: enum_type(package, bundle.i64("Type").unwrap_or(0)),
    }
}

fn bundles_of(package: &Package, list: dtnext_data::List<'_>) -> Vec<RewardBundle> {
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        if let Some(bundle) = list.table(index) {
            out.push(bundle_of(package, bundle));
        }
    }
    out
}

/// 当前生效的签到组（SignStartTime <= now <= SignEndTime），返回 (groupId, 奖励列表)。
fn current_group(package: &Package, now: i64) -> Option<(String, Vec<RewardBundle>)> {
    let keys = package.keys(CHECKIN_TABLE, CHECKIN_GROUPS)?;
    for key in keys {
        let Some(record) = package.record(CHECKIN_TABLE, CHECKIN_GROUPS, &key) else {
            continue;
        };
        let start = record.i64("SignStartTime").unwrap_or(0);
        let end = record.i64("SignEndTime").unwrap_or(0);
        if start > 0 && end > 0 && start <= now && now <= end {
            let rewards = record
                .list("Items")
                .map(|items| {
                    let mut out = Vec::with_capacity(items.len());
                    for index in 0..items.len() {
                        let Some(item) = items.table(index) else {
                            continue;
                        };
                        out.push(RewardBundle {
                            id: item.str("ItemId").unwrap_or("").to_string(),
                            count: item.i64("Count").unwrap_or(0),
                            item_type: enum_type(package, item.i64("ItemType").unwrap_or(0)),
                        });
                    }
                    out
                })
                .unwrap_or_default();
            return Some((key, rewards));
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
    map.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn set_int(map: &mut Map<String, Value>, key: &str, value: i64) {
    map.insert(key.to_string(), Value::from(value));
}

/// 月卡订阅奖励（status.monthlySubscriptionStartTime/EndTime 覆盖 now 时追加）。
fn subscription_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Vec<RewardBundle> {
    let start = state
        .get_i64(&["status", "monthlySubscriptionStartTime"])
        .unwrap_or(0);
    let end = state
        .get_i64(&["status", "monthlySubscriptionEndTime"])
        .unwrap_or(0);
    if start <= 0 || end <= 0 || now < start || now > end {
        return Vec::new();
    }
    let Some(root) = package.root_record(CHECKIN_TABLE, CHECKIN_ROOT_CLASS) else {
        return Vec::new();
    };
    let Some(current_id) = root.str("CurrentMonthlySubId") else {
        return Vec::new();
    };
    // MonthlySubItem 是 dict<string, list<MonthlyDailyBonusGroup>>：索引指向值向量起点，
    // 用 record_list 读；每个档位有 StartTime/EndTime，取覆盖 now 的档（老数据分两档，
    // 都不覆盖时回退最后一档，避免 2020 年档位永不生效）。
    let Some(groups) = package.record_list(CHECKIN_TABLE, CHECKIN_MONTHLY_SUB, current_id) else {
        return Vec::new();
    };
    let mut pick = groups.len().saturating_sub(1);
    for idx in 0..groups.len() {
        let Some(group) = groups.table(idx) else {
            continue;
        };
        let start = group.i64("StartTime").unwrap_or(0);
        let end = group.i64("EndTime").unwrap_or(0);
        if start <= now && now <= end {
            pick = idx;
            break;
        }
    }
    let Some(group) = groups.table(pick) else {
        return Vec::new();
    };
    group
        .list("Items")
        .map(|items| bundles_of(package, items))
        .unwrap_or_default()
}

/// 签到结果（响应里 signInRewards / subscriptionRewards 两个数组）。
#[derive(Debug, Default)]
pub struct CheckInOutcome {
    pub sign_in: Vec<GrantedItem>,
    pub subscription: Vec<GrantedItem>,
    pub changed: bool,
}

/// 每日签到。
pub fn check_in(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<CheckInOutcome, RuleError> {
    let mut map = read_partition(state);
    let mut changed = false;

    // 月签到组切换（官方 refresh:monthly）：当前时间匹配到新组时重置进度。
    if let Some((group_id, _rewards)) = current_group(package, now) {
        let stored = map.get("checkInGroupId").and_then(Value::as_str).unwrap_or("");
        if stored != group_id {
            map.insert("checkInGroupId".to_string(), Value::String(group_id));
            map.insert("checkInHistory".to_string(), Value::Array(Vec::new()));
            set_int(&mut map, "checkInRewardIndex", -1);
            changed = true;
        }
    }

    // 每日重置（官方 refresh:daily）：首次见到该字段只记日期，不推进进度。
    let day = (now + DAILY_REFRESH_OFFSET_SECS).div_euclid(86400);
    let stored_day = map.get("checkInRefreshDay").and_then(Value::as_i64);
    if stored_day != Some(day) {
        if stored_day.is_some() && int_of(&map, "canCheckIn") != 1 {
            set_int(&mut map, "canCheckIn", 1);
            let next = int_of(&map, "checkInRewardIndex") + 1;
            set_int(&mut map, "checkInRewardIndex", next);
        }
        set_int(&mut map, "checkInRefreshDay", day);
        changed = true;
    }

    if int_of(&map, "canCheckIn") != 1 {
        if changed {
            write_partition(state, &map)?;
        }
        return Ok(CheckInOutcome::default());
    }

    // 领取：按当前组与档位发奖，追加一条签到历史。
    let Some((group_id, rewards)) = current_group(package, now) else {
        if changed {
            write_partition(state, &map)?;
        }
        return Ok(CheckInOutcome::default());
    };
    map.insert("checkInGroupId".to_string(), Value::String(group_id));
    set_int(&mut map, "canCheckIn", 0);
    let mut index = int_of(&map, "checkInRewardIndex");
    if index < 0 {
        index = 0;
    }
    let idx = if rewards.is_empty() {
        usize::MAX
    } else {
        (index as usize).min(rewards.len() - 1)
    };
    let mut granted: Vec<GrantedItem> = Vec::new();
    if idx != usize::MAX {
        let reward = rewards[idx].clone();
        if reward.count > 0 && !reward.id.is_empty() {
            granted = grant_rewards(state, Some(package), now, &[reward])?;
        }
        match map.get_mut("checkInHistory").and_then(Value::as_array_mut) {
            Some(history) => history.push(Value::from(0)),
            None => {
                map.insert("checkInHistory".to_string(), Value::Array(vec![Value::from(0)]));
            }
        }
    }
    let subscription = subscription_rewards(state, package, now);
    let subscription_items = if subscription.is_empty() {
        Vec::new()
    } else {
        grant_rewards(state, Some(package), now, &subscription)?
    };
    write_partition(state, &map)?;
    Ok(CheckInOutcome {
        sign_in: granted,
        subscription: subscription_items,
        changed: true,
    })
}

/// 团队收集奖励：势力信赖合计达标才发奖，领取记录写 collectionReward.team。
pub fn team_collection_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(mission) = package.record(HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER, reward_id) else {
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
    let reward = bundle_of(package, item);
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

    team.insert(reward_id.to_string(), Value::from(1));
    state.set_value(&["collectionReward"], Value::Object(collection))?;
    grant_rewards(state, Some(package), now, &[reward])
}

/// 某势力已收集干员的信赖点数合计（charId 去重取最大值，与参考实现同口径）。
fn favor_total(state: &mut PlayerState, package: &Package, power_id: &str) -> i64 {
    let Some(char_keys) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut best: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for inst in char_keys {
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let favor = state
            .get_i64(&["troop", "chars", inst.as_str(), "favorPoint"])
            .unwrap_or(0);
        best.entry(char_id)
            .and_modify(|value| *value = (*value).max(favor))
            .or_insert(favor);
    }
    let mut total = 0;
    for (char_id, favor) in best {
        if belongs_to_power(package, &char_id, power_id) {
            total += favor;
        }
    }
    total
}

fn belongs_to_power(package: &Package, char_id: &str, power_id: &str) -> bool {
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
