//! /mission/* —— 任务确认、任务组奖励与周期点奖励兑换。
//!
//! 语义对齐参考实现 app/game/modules/mission/logic.ts：
//!
//! - 领取判定看存档进度（progress[].value >= target）与持久化 confirmed 标记，
//!   不看 state（官方结构无 confirmed，参考实现在领取时补写；state=3 表示已完成可领取）；
//! - DAILY/WEEKLY 任务领取时累加 missionRewards.dailyPoint/weeklyPoint，并自动兑换
//!   当前生效奖励组里未领取且点数足够的周期奖励（reward_daily_* / reward_weekly_*）；
//! - 其它类型（MAIN/SUB/GUIDE/RETRO/...）直接发任务自身 Rewards；
//! - 任务组：组内任务在存档里全部 state>=3 才发组奖励并置 missionGroups[gid]=1；
//! - 周期奖励兑换：校验未领取与点数余额，扣点、置已领、发奖励。
//!
//! 已知未实现：表外任务（openserver_* 在 openServer 表、活动任务在 ActivityTable、
//! 特勤节点任务在 SpecialOperatorTable）一律按空奖励 no-op；CHAR 奖励暂不发放
//! （见 grant.rs 的 fail-closed 说明）。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

use crate::grant::{grant_rewards, merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};

const MISSION_TABLE: &str = "mission_table";
const MISSION_TYPE_ENUM: &str = "enum__Torappu_MissionType";

/// 任务定义（只取领取所需的最小字段）。
#[derive(Debug, Clone, Default)]
pub struct MissionDef {
    pub ty: String,
    pub periodical_point: i64,
    pub rewards: Vec<RewardBundle>,
}

/// 任务组定义。
#[derive(Debug, Clone, Default)]
pub struct GroupDef {
    pub mission_ids: Vec<String>,
    pub rewards: Vec<RewardBundle>,
}

/// 周期奖励定义（PeriodicalRewards 与 WeeklyRewards 合并视图）。
#[derive(Debug, Clone, Default)]
pub struct PeriodRewardDef {
    pub is_weekly: bool,
    pub cost: i64,
    pub group_id: String,
    pub begin: i64,
    pub end: i64,
    pub rewards: Vec<RewardBundle>,
}

/// 一次领取操作的结果。
#[derive(Debug, Clone, Default)]
pub struct MissionOutcome {
    pub items: Vec<GrantedItem>,
    pub changed: bool,
}

fn enum_name(pkg: &Package, enum_name: &str, value: i64) -> String {
    pkg.enum_name(enum_name, value)
        .unwrap_or("NONE")
        .to_string()
}

fn rewards_of(pkg: &Package, rec: &Record) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    let Some(list) = rec.list("Rewards") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(item) = list.table(i) else { continue };
        let item_type = enum_name(pkg, crate::item::ITEM_TYPE_ENUM, item.i64("Type").unwrap_or(0));
        let id = item.str("Id").unwrap_or("").to_string();
        let count = item.i64("Count").unwrap_or(0);
        if id.is_empty() || count <= 0 {
            continue;
        }
        out.push(RewardBundle {
            id,
            count,
            item_type,
        });
    }
    out
}

/// 读任务定义；表里没有（openServer/活动/特勤任务）返回 None。
pub fn load_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let rec = pkg.record(MISSION_TABLE, "Missions", mission_id)?;
    Some(MissionDef {
        ty: enum_name(pkg, MISSION_TYPE_ENUM, rec.i64("Type").unwrap_or(0)),
        periodical_point: rec.i64("PeriodicalPoint").unwrap_or(0),
        rewards: rewards_of(pkg, &rec),
    })
}

/// 读任务组定义。
pub fn load_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let rec = pkg.record(MISSION_TABLE, "MissionGroups", group_id)?;
    let mut mission_ids = Vec::new();
    if let Some(list) = rec.list("MissionIds") {
        for i in 0..list.len() {
            if let Some(id) = list.str(i) {
                mission_ids.push(id.to_string());
            }
        }
    }
    Some(GroupDef {
        mission_ids,
        rewards: rewards_of(pkg, &rec),
    })
}

/// 读周期奖励定义（先查 DAILY 表，再查 WEEKLY 表）。
pub fn load_period_reward(pkg: &Package, reward_id: &str) -> Option<PeriodRewardDef> {
    if let Some(rec) = pkg.record(MISSION_TABLE, "PeriodicalRewards", reward_id) {
        return Some(PeriodRewardDef {
            is_weekly: false,
            cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
            group_id: rec.str("GroupId").unwrap_or("").to_string(),
            begin: 0,
            end: 0,
            rewards: rewards_of(pkg, &rec),
        });
    }
    let rec = pkg.record(MISSION_TABLE, "WeeklyRewards", reward_id)?;
    Some(PeriodRewardDef {
        is_weekly: true,
        cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
        group_id: rec.str("GroupId").unwrap_or("").to_string(),
        begin: rec.i64("BeginTime").unwrap_or(0),
        end: rec.i64("EndTime").unwrap_or(0),
        rewards: rewards_of(pkg, &rec),
    })
}

/// 当前生效的每日奖励组 id（按时间窗 + 星期几；查不到返回空串）。
pub fn daily_reward_group(pkg: &Package, now: i64) -> String {
    let Some(root) = pkg.root_record(MISSION_TABLE, "clz_Torappu_MissionTable") else {
        return String::new();
    };
    let Some(list) = root.list("DailyMissionPeriodInfo") else {
        return String::new();
    };
    // 1970-01-01 是周四；1=周一 .. 7=周日。
    let weekday = (now.div_euclid(86400) + 3).rem_euclid(7) + 1;
    for i in 0..list.len() {
        let Some(period) = list.table(i) else { continue };
        let start = period.i64("StartTime").unwrap_or(0);
        let end = period.i64("EndTime").unwrap_or(0);
        if now < start || now > end {
            continue;
        }
        let Some(entries) = period.list("PeriodList") else {
            continue;
        };
        for j in 0..entries.len() {
            let Some(entry) = entries.table(j) else { continue };
            let Some(days) = entry.list("Period") else { continue };
            let hit = (0..days.len()).any(|k| days.i64(k) == Some(weekday));
            if hit {
                return entry.str("RewardGroupId").unwrap_or("").to_string();
            }
        }
    }
    String::new()
}

/// 当前生效的每周奖励组 id（时间窗覆盖 now 的组里取字典序最小；查不到返回空串）。
pub fn weekly_reward_group(pkg: &Package, now: i64) -> String {
    let Some(keys) = pkg.keys(MISSION_TABLE, "WeeklyRewards") else {
        return String::new();
    };
    let mut groups: Vec<String> = Vec::new();
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, "WeeklyRewards", &key) else {
            continue;
        };
        let begin = rec.i64("BeginTime").unwrap_or(0);
        let end = rec.i64("EndTime").unwrap_or(0);
        if begin <= now && now <= end {
            if let Some(group) = rec.str("GroupId") {
                if !groups.iter().any(|existing| existing == group) {
                    groups.push(group.to_string());
                }
            }
        }
    }
    groups.sort();
    groups.first().cloned().unwrap_or_default()
}

fn progress_full(state: &mut PlayerState, bucket: &str, mission_id: &str) -> bool {
    let path = ["mission", "missions", bucket, mission_id, "progress"];
    let Some(value) = state.get(&path) else {
        return false;
    };
    let Some(progress) = value.as_array() else {
        return false;
    };
    if progress.is_empty() {
        return false;
    }
    progress.iter().all(|entry| {
        let value = entry.get("value").and_then(|v| v.as_i64()).unwrap_or(0);
        let target = entry.get("target").and_then(|v| v.as_i64()).unwrap_or(0);
        value >= target
    })
}

/// 跨类型桶查任务存档 state（找不到返回 0）。
fn saved_mission_state(state: &mut PlayerState, mission_id: &str) -> i64 {
    let buckets = state.object_keys(&["mission", "missions"]).unwrap_or_default();
    for bucket in buckets {
        if state.contains(&["mission", "missions", bucket.as_str(), mission_id]) {
            return state
                .get_i64(&["mission", "missions", bucket.as_str(), mission_id, "state"])
                .unwrap_or(0);
        }
    }
    0
}

fn confirm_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let Some(def) = load_mission(pkg, mission_id) else {
        return Ok(());
    };
    let bucket = def.ty.clone();
    if state
        .get_i64(&["mission", "missions", bucket.as_str(), mission_id, "confirmed"])
        .unwrap_or(0)
        != 0
    {
        return Ok(());
    }
    if !progress_full(state, &bucket, mission_id) {
        return Ok(());
    }
    state.set_i64(&["mission", "missions", bucket.as_str(), mission_id, "state"], 3)?;
    state.set_i64(&["mission", "missions", bucket.as_str(), mission_id, "confirmed"], 1)?;
    out.changed = true;
    let mut rewards: Vec<RewardBundle> = Vec::new();
    match def.ty.as_str() {
        "DAILY" | "WEEKLY" => {
            let is_weekly = def.ty == "WEEKLY";
            let (point_field, type_key, group) = if is_weekly {
                ("weeklyPoint", "WEEKLY", weekly_reward_group(pkg, now))
            } else {
                ("dailyPoint", "DAILY", daily_reward_group(pkg, now))
            };
            let mut points = state
                .get_i64(&["mission", "missionRewards", point_field])
                .unwrap_or(0)
                .saturating_add(def.periodical_point);
            state.set_i64(&["mission", "missionRewards", point_field], points)?;
            let keys = state
                .object_keys(&["mission", "missionRewards", "rewards", type_key])
                .unwrap_or_default();
            for key in keys {
                let claimed = state
                    .get_i64(&["mission", "missionRewards", "rewards", type_key, key.as_str()])
                    .unwrap_or(0);
                if claimed != 0 {
                    continue;
                }
                let Some(reward_def) = load_period_reward(pkg, &key) else {
                    continue;
                };
                if !group.is_empty() && reward_def.group_id != group {
                    continue;
                }
                if points < reward_def.cost {
                    continue;
                }
                points -= reward_def.cost;
                state.set_i64(&["mission", "missionRewards", point_field], points)?;
                state.set_i64(
                    &["mission", "missionRewards", "rewards", type_key, key.as_str()],
                    1,
                )?;
                rewards.extend(reward_def.rewards);
            }
        }
        _ => {
            rewards.extend(def.rewards);
        }
    }
    let granted = grant_rewards(state, Some(pkg), now, &rewards)?;
    merge_items(&mut out.items, granted);
    Ok(())
}

/// /mission/confirmMission。
pub fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one(state, pkg, now, mission_id, &mut out)?;
    Ok(out)
}

/// /mission/confirmMissionList（逐条领取并聚合奖励）。
pub fn confirm_mission_list(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        confirm_one(state, pkg, now, mission_id, &mut out)?;
    }
    Ok(out)
}

/// /mission/autoConfirmMissions（按类型遍历存档任务）。
pub fn auto_confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if mission_type.is_empty() {
        return Ok(out);
    }
    let ids = state
        .object_keys(&["mission", "missions", mission_type])
        .unwrap_or_default();
    for mission_id in ids {
        confirm_one(state, pkg, now, &mission_id, &mut out)?;
    }
    Ok(out)
}

/// /mission/confirmMissionGroup。
pub fn confirm_mission_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if state
        .get_i64(&["mission", "missionGroups", group_id])
        .unwrap_or(0)
        != 0
    {
        return Ok(out);
    }
    let Some(group) = load_group(pkg, group_id) else {
        return Ok(out);
    };
    if group.mission_ids.is_empty() {
        return Ok(out);
    }
    for mission_id in &group.mission_ids {
        if saved_mission_state(state, mission_id) < 3 {
            return Ok(out);
        }
    }
    let granted = grant_rewards(state, Some(pkg), now, &group.rewards)?;
    state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    merge_items(&mut out.items, granted);
    out.changed = true;
    Ok(out)
}

/// /mission/confirmMultiGroupMissionList（逐组领取并聚合奖励）。
pub fn confirm_multi_group_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for group_id in group_ids {
        let group_outcome = confirm_mission_group(state, pkg, now, group_id)?;
        merge_items(&mut out.items, group_outcome.items);
        out.changed |= group_outcome.changed;
    }
    Ok(out)
}

/// /mission/exchangeMissionRewards。
pub fn exchange_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some(reward_def) = load_period_reward(pkg, reward_id) else {
        return Ok(out);
    };
    let (point_field, type_key) = if reward_def.is_weekly {
        ("weeklyPoint", "WEEKLY")
    } else {
        ("dailyPoint", "DAILY")
    };
    if state
        .get_i64(&["mission", "missionRewards", "rewards", type_key, reward_id])
        .unwrap_or(0)
        != 0
    {
        return Ok(out);
    }
    let points = state
        .get_i64(&["mission", "missionRewards", point_field])
        .unwrap_or(0);
    if points < reward_def.cost {
        return Ok(out);
    }
    state.set_i64(&["mission", "missionRewards", point_field], points - reward_def.cost)?;
    state.set_i64(
        &["mission", "missionRewards", "rewards", type_key, reward_id],
        1,
    )?;
    let granted = grant_rewards(state, Some(pkg), now, &reward_def.rewards)?;
    merge_items(&mut out.items, granted);
    out.changed = true;
    Ok(out)
}
