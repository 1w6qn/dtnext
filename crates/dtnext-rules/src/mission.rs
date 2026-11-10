//! /mission/* —— 任务确认、任务组奖励、周期点奖励兑换，以及任务进度引擎。
//!
//! 语义对齐参考实现（D:/develop/ref/LocalArknights MissionHelper + 官方 mission_table）：
//!
//! - 任务表 Missions 的 Type 决定存档桶（MAIN/DAILY/WEEKLY/SUB/GUIDE/RETRO/...），
//!   state：1=未解锁 2=进行中 3=已领取；
//! - 进度引擎有两种来源：
//!   1) 事件推进：关卡通关、消耗理智、购买、制造、送线索等由调用方 add_progress
//!      / on_stage_cleared 增量推进；
//!   2) 状态回算：CompleteMainStage / CompleteAnyStage / HasChar / HasRoom 等
//!      可从玩家存档直接算出的模板，在 refresh 时重算（参考实现 evaluateValue）；
//! - 领取：progress 全满且 state != 3 → state=3、progress 拉满、发任务奖励；
//!   DAILY/WEEKLY 额外累加 PeriodicalPoint 并按当期档位自动兑换里程碑奖励；
//!   之后把同链的下一个任务置为进行中（state=2）并立即回算一次；
//! - 播种：SPECIAL_OPERATOR 桶按 SpecialOperatorTable.NodeUnlockMissionData 补齐
//!   （state=1、progress 空），特勤干员周任务板解锁后按 SoCharMissionGroupInfo 当前生效组
//!   补齐 SPECIAL_OPERATOR_WEEKLY（链头 state=2）；
//! - 每日/每周刷新（本地 04:00 边界，锚是官方 `status.lastRefreshTs`，对齐参考实现 refreshTime）：
//!   跨天整桶重建 DAILY 为当前周期的任务组、跨周整桶重建 WEEKLY（全部 WEEKLY 类型任务）
//!   与 SPECIAL_OPERATOR_WEEKLY（当前生效组），同时清零点数与里程碑领取标记，
//!   并把 lastRefreshTs / lastOnlineTs 一起推进到 now（客户端可见；官方 refreshTime 同一事务写两个字段）；
//! - SUB 新手任务组按 missionGroup 初始化（首任务 state=2，其余 state=1），
//!   带 unlockCondition/PreMissionIds 的组在条件满足后解锁；
//! - 未实现的 template 不做回算（保持存档原值），由后续切片的触发点补推进。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};

const MISSION_TABLE: &str = "mission_table";
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_MISSION_FIELD: &str = "MissionData";
const SPECIAL_OPERATOR_TABLE: &str = "special_operator_table";
const SPECIAL_OPERATOR_CLASS: &str = "clz_Torappu_SpecialOperatorTable";
const SPECIAL_OPERATOR_MISSION_FIELD: &str = "NodeUnlockMissionData";
/// 枢纽活动（ARK_HUB）任务奖励的枢纽币 id：领取时同步累加枢纽币与对应商店币。
const ARKHUB_MISSION_COIN_ITEM: &str = "act1arkhub_token_seal";
/// 活动任务的存档桶名（官方 MissionType 无此枚举，按参考实现约定使用字符串桶）。
const ACTIVITY_MISSION_TYPE: &str = "ACTIVITY";
/// 特勤干员任务桶名。
const SPECIAL_OPERATOR_MISSION_TYPE: &str = "SPECIAL_OPERATOR";
const MISSION_TYPE_ENUM: &str = "enum__Torappu_MissionType";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTER_CONTAINER: &str = "Characters";
const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";
const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
const FAVOR_TABLE: &str = "favor_table";
const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";
const DEFAULT_MAX_FAVOR: i64 = 25570;

pub const MISSION_STATE_LOCKED: i64 = 1;
pub const MISSION_STATE_ACTIVE: i64 = 2;
pub const MISSION_STATE_CLAIMED: i64 = 3;

/// 每日 04:00（UTC+8 语义，按秒偏移折算）重置边界。
const DAILY_RESET_OFFSET_SECS: i64 = 4 * 3600;
/// 新手任务组（SUB 桶为空时初始化）。
const NEWBIE_SUB_GROUP: &str = "sub_g_1";
const SUB_SYNCED_KEY: [&str; 2] = ["mission", "subSynced"];
/// 普通周任务桶名（MissionType 枚举名）。
const WEEKLY_MISSION_TYPE: &str = "WEEKLY";
/// 特勤干员周任务桶名（独立于 MissionGroups 周期组，来自 SoCharMissionGroupInfo）。
const SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE: &str = "SPECIAL_OPERATOR_WEEKLY";
/// 官方周期锚：`status.lastRefreshTs`（秒）。参考实现 refreshTime 以它为日/周/月刷新基准。
const LAST_REFRESH_PATH: [&str; 2] = ["status", "lastRefreshTs"];
/// 在线时间戳：官方 refreshTime 在同一次事务里与 lastRefreshTs 一起写（参考实现 timerefresh.lua:155-205），
/// 社交名片用它显示「最后在线」，本仓此前只写 lastRefreshTs 导致该字段永远是初值。
const LAST_ONLINE_PATH: [&str; 2] = ["status", "lastOnlineTs"];

/// 任务定义（领取与进度引擎所需的全部字段）。
#[derive(Debug, Clone, Default)]
pub struct MissionDef {
    pub id: String,
    pub ty: String,
    pub template: String,
    pub template_type: String,
    pub param: Vec<String>,
    pub pre_mission_ids: Vec<String>,
    pub unlock_condition: String,
    pub unlock_param: Vec<String>,
    pub mission_group: String,
    pub periodical_point: i64,
    pub have_sub_mission_to_unlock: bool,
    pub count_end_ts: i64,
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
    pub id: String,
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

fn str_list(rec: &Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = rec.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}

fn rewards_of(pkg: &Package, rec: &Record<'_>) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    let Some(list) = rec.list("Rewards") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(item) = list.table(i) else { continue };
        let item_type = enum_name(pkg, ITEM_TYPE_ENUM, item.i64("Type").unwrap_or(0));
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

/// 只读任务定义（不含 Rewards，用于批量扫描）。
fn meta_of(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let rec = pkg.record(MISSION_TABLE, "Missions", mission_id)?;
    Some(MissionDef {
        id: mission_id.to_string(),
        ty: enum_name(pkg, MISSION_TYPE_ENUM, rec.i64("Type").unwrap_or(0)),
        template: rec.str("Template").unwrap_or("").to_string(),
        template_type: rec.str("TemplateType").unwrap_or("").to_string(),
        param: str_list(&rec, "Param"),
        pre_mission_ids: str_list(&rec, "PreMissionIds"),
        unlock_condition: rec.str("UnlockCondition").unwrap_or("").to_string(),
        unlock_param: str_list(&rec, "UnlockParam"),
        mission_group: rec.str("MissionGroup").unwrap_or("").to_string(),
        periodical_point: rec.i64("PeriodicalPoint").unwrap_or(0),
        have_sub_mission_to_unlock: rec.bool("HaveSubMissionToUnlock").unwrap_or(false),
        count_end_ts: rec.i64("CountEndTs").unwrap_or(-1),
        rewards: Vec::new(),
    })
}

/// 读任务定义（含奖励）。
pub fn load_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let mut meta = meta_of(pkg, mission_id)?;
    let rec = pkg.record(MISSION_TABLE, "Missions", mission_id)?;
    meta.rewards = rewards_of(pkg, &rec);
    Some(meta)
}

/// 读任务组定义。
pub fn load_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let rec = pkg.record(MISSION_TABLE, "MissionGroups", group_id)?;
    Some(GroupDef {
        mission_ids: str_list(&rec, "MissionIds"),
        rewards: rewards_of(pkg, &rec),
    })
}

/// 读周期奖励定义（先查 DAILY 表，再查 WEEKLY 表）。
pub fn load_period_reward(pkg: &Package, reward_id: &str) -> Option<PeriodRewardDef> {
    if let Some(rec) = pkg.record(MISSION_TABLE, "PeriodicalRewards", reward_id) {
        return Some(PeriodRewardDef {
            is_weekly: false,
            id: reward_id.to_string(),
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
        id: reward_id.to_string(),
        cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
        group_id: rec.str("GroupId").unwrap_or("").to_string(),
        begin: rec.i64("BeginTime").unwrap_or(0),
        end: rec.i64("EndTime").unwrap_or(0),
        rewards: rewards_of(pkg, &rec),
    })
}

/// 每日任务周期（时间窗 + 星期几）当前生效的 (任务组 id, 奖励组 id)。
///
/// 数据：`DailyMissionPeriodInfo[]`，每项 `{StartTime, EndTime, PeriodList[{Period[], MissionGroupId, RewardGroupId}]}`；
/// `Period` 是星期列表（1=周一 .. 7=周日）。同一天既有任务组也有奖励组（两者 id 不同）。
fn daily_period_groups(pkg: &Package, now: i64) -> (String, String) {
    let Some(root) = pkg.root_record(MISSION_TABLE, "clz_Torappu_MissionTable") else {
        return (String::new(), String::new());
    };
    let Some(list) = root.list("DailyMissionPeriodInfo") else {
        return (String::new(), String::new());
    };
    // 1970-01-01 是周四；1=周一 .. 7=周日。星期几必须按服务器本地时区（UTC+8）算，
    // 否则本地 00:00-08:00 期间会用到前一天的周期。
    let local_day = (now + 8 * 3600).div_euclid(86400);
    let weekday = (local_day + 3).rem_euclid(7) + 1;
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
                return (
                    entry.str("MissionGroupId").unwrap_or("").to_string(),
                    entry.str("RewardGroupId").unwrap_or("").to_string(),
                );
            }
        }
    }
    (String::new(), String::new())
}

/// 当前生效的每日任务组 id（`MissionGroups` 的键；查不到返回空串）。
pub fn daily_mission_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).0
}

/// 当前生效的每日奖励组 id（按时间窗 + 星期几；查不到返回空串）。
pub fn daily_reward_group(pkg: &Package, now: i64) -> String {
    daily_period_groups(pkg, now).1
}
/// 当前生效的每周奖励组 id：在时间窗覆盖 now 的配置里取 BeginTime 最大的一组
///（同一组的多档配置共享同一窗口；历史窗口可能重叠，不能按字典序取）。
pub fn weekly_reward_group(pkg: &Package, now: i64) -> String {
    let Some(keys) = pkg.keys(MISSION_TABLE, "WeeklyRewards") else {
        return String::new();
    };
    let mut best: Option<(i64, String)> = None;
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, "WeeklyRewards", &key) else {
            continue;
        };
        let begin = rec.i64("BeginTime").unwrap_or(0);
        let end = rec.i64("EndTime").unwrap_or(0);
        if now < begin || now > end {
            continue;
        }
        let Some(group) = rec.str("GroupId") else { continue };
        if best.as_ref().map(|(b, _)| begin > *b).unwrap_or(true) {
            best = Some((begin, group.to_string()));
        }
    }
    best.map(|(_, group)| group).unwrap_or_default()
}

/// 当前奖励组的全部档位（按 SortIndex 升序）。自动兑换必须按表里的档位走，
/// 不能只遍历存档里已有的键：新周期首次领取时存档还没有当前组的键。
fn period_rewards_for_group(
    pkg: &Package,
    is_weekly: bool,
    group: &str,
    now: i64,
) -> Vec<(i64, PeriodRewardDef)> {
    let container = if is_weekly {
        "WeeklyRewards"
    } else {
        "PeriodicalRewards"
    };
    let Some(keys) = pkg.keys(MISSION_TABLE, container) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, container, &key) else {
            continue;
        };
        let def = PeriodRewardDef {
            is_weekly,
            id: key.clone(),
            cost: rec.i64("PeriodicalPointCost").unwrap_or(0),
            group_id: rec.str("GroupId").unwrap_or("").to_string(),
            begin: rec.i64("BeginTime").unwrap_or(0),
            end: rec.i64("EndTime").unwrap_or(0),
            rewards: rewards_of(pkg, &rec),
        };
        if !group.is_empty() && def.group_id != group {
            continue;
        }
        if group.is_empty() && is_weekly && (now < def.begin || now > def.end) {
            continue;
        }
        let sort = rec.i64("SortIndex").unwrap_or(0);
        out.push((sort, def));
    }
    out.sort_by_key(|(sort, _)| *sort);
    out
}

// —— 状态路径与读写 ——

fn state_path<'a>(bucket: &'a str, mission_id: &'a str) -> [&'a str; 4] {
    ["mission", "missions", bucket, mission_id]
}

fn state_of(state: &mut PlayerState, bucket: &str, mission_id: &str) -> i64 {
    let path = state_path(bucket, mission_id);
    state.get_i64(&[path[0], path[1], path[2], path[3], "state"]).unwrap_or(0)
}

fn stage_state(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn stage_complete_times(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0)
}

fn int_or(text: &str, default: i64) -> i64 {
    text.parse::<i64>().unwrap_or(default)
}

/// 前置任务 + 关卡解锁条件判定。
pub fn is_unlocked(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> bool {
    let Some(meta) = meta_of(pkg, mission_id) else {
        return false;
    };
    for pre in &meta.pre_mission_ids {
        let Some(pre_meta) = meta_of(pkg, pre) else { continue };
        if state_of(state, &pre_meta.ty, pre) != MISSION_STATE_CLAIMED {
            return false;
        }
    }
    if meta.unlock_condition == "StageCondition" && meta.unlock_param.len() >= 2 {
        let min_state = int_or(&meta.unlock_param[0], 1);
        let stage_id = &meta.unlock_param[1];
        if stage_state(state, stage_id) < min_state {
            return false;
        }
    }
    true
}

fn mark_group(state: &mut PlayerState, meta: &MissionDef, value: i64) -> Result<(), RuleError> {
    let group = if meta.mission_group.is_empty() {
        meta.id.as_str()
    } else {
        meta.mission_group.as_str()
    };
    state.set_i64(&["mission", "missionGroups", group], value)?;
    Ok(())
}

fn progress_of(state: &mut PlayerState, meta: &MissionDef) -> Vec<(i64, i64)> {
    let path = state_path(&meta.ty, &meta.id);
    let Some(value) = state.get(&[path[0], path[1], path[2], path[3], "progress"]) else {
        return Vec::new();
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array
        .iter()
        .map(|entry| {
            (
                entry.get("target").and_then(|v| v.as_i64()).unwrap_or(0),
                entry.get("value").and_then(|v| v.as_i64()).unwrap_or(0),
            )
        })
        .collect()
}

fn progress_full(state: &mut PlayerState, meta: &MissionDef) -> bool {
    let progress = progress_of(state, meta);
    !progress.is_empty() && progress.iter().all(|(target, value)| value >= target)
}

/// 写任务节点：state + 单条 progress（官方结构；历史存档里被复制成 29 条的脏数据也归一）。
fn set_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let target = target.max(1);
    let value = value.max(0).min(target);
    write_node(state, meta, node_state, target, value)
}

/// 写入任务节点（不做 value 夹取，调用方负责口径）。
fn write_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let node = json!({
        "state": node_state,
        "progress": [{ "target": target, "value": value }],
    });
    let path = state_path(&meta.ty, &meta.id);
    let current = state.get(&[path[0], path[1], path[2], path[3]]);
    if current.as_ref() == Some(&node) {
        return Ok(false);
    }
    state.set_value(&[path[0], path[1], path[2], path[3]], node)?;
    Ok(true)
}

/// 写入「目标值与真实门槛分离」的任务节点（模板 GainTeamChar）。
///
/// 官方存档里该模板的 `progress.target` 恒为 1，而 `value` 会累计到 Param[1]
/// （guide_43=1、guide_48=3，真实存档 guide_48 就是 `value:3/target:1`），
/// 所以不能复用 [`set_node`]（它把 value 夹到 target，永远最多到 1）。
fn set_team_char_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    target: i64,
    value: i64,
    cap: i64,
) -> Result<bool, RuleError> {
    let target = target.max(1);
    let value = value.max(0).min(cap.max(1));
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

// —— 模板回算 ——

fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
    let Some(rec) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id) else {
        return 0;
    };
    // 内容包的 Rarity 是整数枚举（TIER_1=0 … TIER_6=5），任务参数用 1 基星级（4/5/6）。
    if let Some(rarity) = rec.i64("Rarity") {
        return rarity + 1;
    }
    let Some(rarity) = rec.str("Rarity") else {
        return 0;
    };
    match rarity.rsplit_once('_') {
        Some((_, digits)) => digits.parse::<i64>().unwrap_or(0),
        None => 0,
    }
}

fn char_profession(pkg: &Package, char_id: &str) -> String {
    pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id)
        .and_then(|rec| rec.str("Profession"))
        .unwrap_or("")
        .to_string()
}

fn has_char_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    // Param = [变体, 需要数量, ?, 需要等级, 需要星级, 职业(ALL=不限)]
    if meta.param.len() < 5 {
        return -1;
    }
    let need_count = int_or(&meta.param[1], 1).max(1);
    let need_level = int_or(&meta.param[3], 1);
    let need_rarity = int_or(&meta.param[4], 0);
    let profession = meta.param.get(5).cloned().unwrap_or_else(|| "ALL".to_string());
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let level = state
            .get_i64(&["troop", "chars", inst.as_str(), "level"])
            .unwrap_or(0);
        if level < need_level {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        if char_rarity(pkg, &char_id) < need_rarity {
            continue;
        }
        if profession != "ALL" && char_profession(pkg, &char_id) != profession {
            continue;
        }
        matched += 1;
        if matched >= need_count {
            return 1;
        }
    }
    0
}

/// HasEquipment：Param = [变体, 稀有度(^), 装备等级(^), 目标数量]。
///
/// 精二干员（evolvePhase >= 2）身上每个「稀有度命中且等级命中」的装备各计 1；
/// 与参考实现 packaging 后的事件计数口径一致，但改为从存档回算（不再依赖事件）。
fn has_equipment_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let need_count = int_or(&meta.param[3], 1).max(1);
    let rarities: Vec<i64> = meta.param[1]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let levels: Vec<i64> = meta.param[2]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let phase = state
            .get_i64(&["troop", "chars", inst.as_str(), "evolvePhase"])
            .unwrap_or(0);
        if phase < 2 {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let rarity = char_rarity(pkg, &char_id);
        if !rarities.is_empty() && !rarities.contains(&rarity) {
            continue;
        }
        let Some(equip) = state.get(&["troop", "chars", inst.as_str(), "equip"]) else {
            continue;
        };
        let Some(map) = equip.as_object() else {
            continue;
        };
        for entry in map.values() {
            let level = entry.get("level").and_then(serde_json::Value::as_i64).unwrap_or(0);
            if levels.is_empty() || levels.contains(&level) {
                matched += 1;
                if matched >= need_count {
                    return need_count;
                }
            }
        }
    }
    matched
}

fn has_room_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    // Param = [变体, ?, 需要等级, 房间类型]
    if meta.param.len() < 4 {
        return -1;
    }
    let need_level = int_or(&meta.param[2], 1);
    let room_type = &meta.param[3];
    let Some(slots) = state.object_keys(&["building", "roomSlots"]) else {
        return 0;
    };
    for slot in slots {
        let room_id = state
            .get_str(&["building", "roomSlots", slot.as_str(), "roomId"])
            .unwrap_or_default();
        if room_id != *room_type {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "level"])
            .unwrap_or(0);
        let slot_state = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "state"])
            .unwrap_or(0);
        if level >= need_level && slot_state == 2 {
            return 1;
        }
    }
    0
}

/// 从存档回算模板进度；返回 -1 表示该模板无法状态回算（保持原值）。
fn evaluate_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    match meta.template.as_str() {
        "CompleteMainStage" if meta.param.len() >= 3 => {
            let stage_id = &meta.param[1];
            let target = int_or(&meta.param[2], 1).max(1);
            stage_complete_times(state, stage_id).min(target)
        }
        "CompleteStage" if meta.param.len() >= 2 => {
            let branch = param_at(meta, 0);
            let joined = param_at(meta, 1);
            match branch {
                // 分支 0：指定关卡（^ 分隔）三星通关各计 1 —— 用存档 completeTimes 回算。
                "0" => {
                    let target = int_or(param_at(meta, 2), 1).max(1);
                    let mut times = 0;
                    for one in joined.split('^') {
                        if stage_state(state, one) >= 2 {
                            times += stage_complete_times(state, one);
                        }
                    }
                    times.min(target)
                }
                // 分支 2：任意关卡通关状态达到 param[1] 的次数（存档无法区分离散场次，保持原值）。
                // 分支 3/4：演习 / 突袭关节，无法从存档回算。
                _ => -1,
            }
        }
        "CompleteAnyStage" if meta.param.len() >= 3 => {
            let joined = &meta.param[1];
            let mut need_state = int_or(&meta.param[2], 2);
            if need_state > 3 {
                need_state = 3;
            }
            for stage_id in joined.split('^') {
                if stage_state(state, stage_id) >= need_state {
                    return 1;
                }
            }
            0
        }
        "HasChar" => has_char_value(state, pkg, meta),
        "HasRoom" => has_room_value(state, meta),
        "CharIntimacy" => char_intimacy_value(state, pkg, meta),
        "HasEquipment" => has_equipment_value(state, pkg, meta),
        // 玩家等级（Param[1] 目标等级）：直接读存档等级回算。
        "UpgradePlayer" if meta.param.len() >= 2 => state
            .get_i64(&["status", "level"])
            .unwrap_or(0)
            .max(0)
            .min(int_or(&meta.param[1], 1).max(1)),
        // 势力全员收集：按当前存档已全员收集的势力数回算（真实门槛在 Param[1]）。
        "GainTeamChar" => {
            let cap = int_or(param_at(meta, 1), 1).max(1);
            completed_power_count(state, pkg).min(cap)
        }
        _ => -1,
    }
}

/// 回算单个任务（仅 state=2），返回是否已达成。
fn refresh_mission(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE {
        return Ok(false);
    }
    let value = evaluate_value(state, pkg, meta);
    if value < 0 {
        return Ok(false);
    }
    let progress = progress_of(state, meta);
    if progress.is_empty() {
        return Ok(false);
    }
    let mut target = progress[0].0;
    if matches!(meta.template.as_str(), "CompleteAnyStage" | "HasChar" | "HasRoom") {
        target = 1;
    }
    // GainTeamChar：官方存档写入的 progress.target 恒为 1，真实门槛在 Param[1]
    // （guide_43=1、guide_48=3），因此数值按 Param[1] 封顶、写回仍保留官方 target 形状。
    let cap = if meta.template == "GainTeamChar" {
        int_or(param_at(meta, 1), 1).max(1)
    } else {
        target
    };
    let value = value.min(cap);
    if meta.template == "GainTeamChar" {
        set_team_char_node(state, meta, target, value, cap)?;
    } else {
        set_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
    }
    Ok(value >= cap)
}

// —— 公开的进度推进入口 ——

/// 关卡通关：推进 CompleteMainStage / CompleteAnyStage 模板的任务。
pub fn on_stage_cleared(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    complete_times: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        let hit = match meta.template.as_str() {
            "CompleteMainStage" => {
                meta.param.get(1).map(String::as_str) == Some(stage_id)
            }
            // 只有分支 0（指定关卡列表）是「命中该关」语义；分支 2/3/4 由战斗事件处理。
            "CompleteStage" => {
                meta.param.first().map(String::as_str) == Some("0")
                    && meta
                        .param
                        .get(1)
                        .map(|joined| joined.split('^').any(|one| one == stage_id))
                        .unwrap_or(false)
            }
            "CompleteAnyStage" => meta
                .param
                .get(1)
                .map(|joined| joined.split('^').any(|one| one == stage_id))
                .unwrap_or(false),
            _ => false,
        };
        if !hit {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) == MISSION_STATE_CLAIMED {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let target = int_or(meta.param.get(2).map(String::as_str).unwrap_or("1"), 1).max(1);
        let value = complete_times.min(target);
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target, value)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件推进：把同模板的所有进行中任务 +delta（参考实现 addProgress）。
pub fn add_progress(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.template != template {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((target, value)) = progress.first().copied() else {
            continue;
        };
        if target <= 0 || value >= target {
            continue;
        }
        let next = (value + delta).min(target);
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 通用推进：按模板过滤，其它条件与 `add_progress` 一致（只推进进行中、已解锁、未满的任务）。
fn add_progress_where(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    delta: i64,
    accept: &dyn Fn(&MissionDef) -> bool,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.template != template {
            continue;
        }
        if !accept(&meta) {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((target, value)) = progress.first().copied() else {
            continue;
        };
        if target <= 0 || value >= target {
            continue;
        }
        let next = (value + delta).min(target);
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 信赖点 → 显示百分比（favor_table.FavorFrames；到 MaxFavor 为 200）。
///
/// 与勋章引擎同口径：最大值为 200%，帧表向下取最近一档。
fn favor_percent_of(pkg: &Package, favor_point: i64) -> i64 {
    let Some(root) = pkg.root_record(FAVOR_TABLE, FAVOR_CLASS) else {
        return 0;
    };
    let max_favor = root.i64("MaxFavor").unwrap_or(DEFAULT_MAX_FAVOR);
    if favor_point >= max_favor {
        return 200;
    }
    let Some(frames) = root.list("FavorFrames") else {
        return 0;
    };
    let mut percent = 0;
    for index in 0..frames.len() {
        let Some(frame) = frames.table(index) else {
            continue;
        };
        let Some(data) = frame.table("Data") else {
            continue;
        };
        let need = data.i64("FavorPoint").unwrap_or(i64::MAX);
        if favor_point >= need {
            percent = data.i64("Percent").unwrap_or(percent);
        }
    }
    percent
}

/// 状态回算：信赖达到 Param[2]% 的干员数（`CharIntimacy`）。
fn char_intimacy_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    // Param = [占位, 目标干员数, 信赖百分比阈值]
    if meta.param.len() < 3 {
        return -1;
    }
    let need = int_or(&meta.param[2], 0);
    if need <= 0 {
        return -1;
    }
    let Some(chars) = state.get(&["troop", "chars"]) else {
        return 0;
    };
    let Some(map) = chars.as_object() else {
        return 0;
    };
    let mut matched = 0;
    for char in map.values() {
        let point = char.get("favorPoint").and_then(serde_json::Value::as_i64).unwrap_or(0);
        if favor_percent_of(pkg, point) >= need {
            matched += 1;
        }
    }
    matched
}

/// 事件：提升干员潜能（`BoostPotential` 分支 1，按提升后的潜能等级判定）。
pub fn on_boost_potential(
    state: &mut PlayerState,
    pkg: &Package,
    target_rank: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, "BoostPotential", 1, &|meta| {
        param_at(meta, 0) == "1" && target_rank >= int_or(param_at(meta, 2), 1)
    })
}

/// 事件：保存编队（`SquadFormation` 分支 0，每次 +1）。
pub fn on_squad_formation(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SquadFormation", "0", 1)
}

/// 事件：编队改名（`ChangeSquadName` 分支 0，每次 +1）。
pub fn on_change_squad_name(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "ChangeSquadName", "0", 1)
}

/// 事件：编辑名片（`EditBusinessCard` 分支 0，每次 +1）。
pub fn on_edit_business_card(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "EditBusinessCard", "0", 1)
}

/// 事件：设置助战干员列表（`SetAssistCharList` 分支 1，每次 +1）。
pub fn on_set_assist_char_list(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SetAssistCharList", "1", 1)
}

/// 事件：设置基建助战位（`SetBuildingAssist` 分支 0，每次 +1）。
pub fn on_set_building_assist(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SetBuildingAssist", "0", 1)
}

/// 事件：发送线索（`SendClue` 分支 0，每次 +1）。
pub fn on_send_clue(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SendClue", "0", 1)
}

/// 事件：访问好友基建（`VisitBuilding` 分支 0，每次 +1）。
pub fn on_visit_building(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "VisitBuilding", "0", 1)
}

/// 事件：干员心情（基建 ap）恢复（`RecoverCharBaseAp` 分支 0，按恢复人数累加）。
pub fn on_recover_char_base_ap(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_branch(state, pkg, "RecoverCharBaseAp", "0", count)
}

/// 模板参数取值（越界返回空串）。
fn param_at(meta: &MissionDef, index: usize) -> &str {
    meta.param.get(index).map(String::as_str).unwrap_or("")
}

/// 按模板参数分支（`Param[0]`）推进进度：事件驱动型模板用。
pub fn add_progress_branch(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, template, delta, &|meta| param_at(meta, 0) == branch)
}

/// 事件：开始一次公开招募（`NormalGacha` / `BoostNormalGacha` 各 +1）。
pub fn on_recruit_start(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "NormalGacha", "0", 1)?;
    touched += add_progress_branch(state, pkg, "BoostNormalGacha", "0", 1)?;
    Ok(touched)
}

/// 事件：商店购买成功。
///
/// 参考实现 `BuyShopItem` 分支语义：0 = LS/HS/ES 各计 1；1 = 信用商店（SOCIAL）计 1；
/// 3 = 信用商店按花费的社交点累计。
pub fn on_shop_purchase(
    state: &mut PlayerState,
    pkg: &Package,
    shop_type: &str,
    social_point: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    match shop_type {
        "LS" | "HS" | "ES" => {
            touched += add_progress_branch(state, pkg, "BuyShopItem", "0", 1)?;
        }
        "SOCIAL" => {
            touched += add_progress_branch(state, pkg, "BuyShopItem", "1", 1)?;
            if social_point > 0 {
                touched += add_progress_branch(state, pkg, "BuyShopItem", "3", social_point)?;
            }
        }
        _ => {}
    }
    Ok(touched)
}

/// 事件：制造站结算收集产物。
///
/// `ManufactureItem` 分支：1 = 任意产出按数量累加；0 = 指定物品（Param[2]）累加数量；
/// 2 = 物品集合（Param[2] 以 `#` 分隔）命中任意一个计 1（此处按产出数量累加，与分支 0 同口径）。
pub fn on_manufacture_settle(
    state: &mut PlayerState,
    pkg: &Package,
    gained: &[(String, i64)],
    total: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if total > 0 {
        touched += add_progress_branch(state, pkg, "ManufactureItem", "1", total)?;
    }
    for (item_id, count) in gained {
        if *count <= 0 {
            continue;
        }
        let wanted = item_id.as_str();
        touched += add_progress_where(state, pkg, "ManufactureItem", *count, &|meta| match param_at(meta, 0) {
            "0" => param_at(meta, 2) == wanted,
            "2" => param_at(meta, 2).split('#').any(|value| value == wanted),
            _ => false,
        })?;
    }
    Ok(touched)
}

/// 事件：贸易站交付订单（`DeliveryOrder` 分支 0/1 行为一致，按交付单数累加）。
pub fn on_delivery_order(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_branch(state, pkg, "DeliveryOrder", "0", count)?;
    touched += add_progress_branch(state, pkg, "DeliveryOrder", "1", count)?;
    Ok(touched)
}

/// 事件：加工站合成（`WorkshopSynthesis` 分支 0，按产物 id 与数量累加）。
pub fn on_workshop_synthesis(
    state: &mut PlayerState,
    pkg: &Package,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_where(state, pkg, "WorkshopSynthesis", count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == item_id
    })
}

/// 事件：干员升级（`UpgradeChar` 分支 0 计次；分支 1 按升级后的精英阶段与等级判定）。
pub fn on_char_upgrade(
    state: &mut PlayerState,
    pkg: &Package,
    char_inst_id: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeChar", "0", 1)?;
    if char_inst_id > 0 {
        let key = char_inst_id.to_string();
        let phase = state
            .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
            .unwrap_or(0);
        let level = state
            .get_i64(&["troop", "chars", key.as_str(), "level"])
            .unwrap_or(0);
        touched += add_progress_where(state, pkg, "UpgradeChar", 1, &|meta| {
            param_at(meta, 0) == "1"
                && phase >= int_or(param_at(meta, 2), 0)
                && level >= int_or(param_at(meta, 3), 0)
        })?;
    }
    Ok(touched)
}

/// 事件：干员精英化（`EvolveChar` 分支 1，按目标精英阶段判定）。
pub fn on_evolve_char(
    state: &mut PlayerState,
    pkg: &Package,
    new_phase: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, "EvolveChar", 1, &|meta| {
        param_at(meta, 0) == "1" && new_phase >= int_or(param_at(meta, 2), 1)
    })
}

/// 事件：技能升级（`UpgradeSkill` 分支 0 计次；分支 1 按升级后等级累加）。
pub fn on_upgrade_skill(
    state: &mut PlayerState,
    pkg: &Package,
    target_level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSkill", "0", 1)?;
    if target_level > 0 {
        touched += add_progress_branch(state, pkg, "UpgradeSkill", "1", target_level)?;
    }
    Ok(touched)
}

/// 事件：领取昨日社交点（`ReceiveSocialPoint` 分支 0 按点数累加、分支 1 每次领取计 1）。
pub fn on_receive_social_point(
    state: &mut PlayerState,
    pkg: &Package,
    points: i64,
) -> Result<usize, RuleError> {
    if points <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_branch(state, pkg, "ReceiveSocialPoint", "0", points)?;
    touched += add_progress_branch(state, pkg, "ReceiveSocialPoint", "1", 1)?;
    Ok(touched)
}

/// 事件：获得干员信赖（`GainIntimacy` 分支 0，按信赖点数累加）。
pub fn on_gain_intimacy(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_branch(state, pkg, "GainIntimacy", "0", count)
}

// —— 任务组（SUB 新手任务链）——

fn suffix_of(mission_id: &str) -> i64 {
    mission_id
        .rsplit_once('_')
        .and_then(|(_, tail)| tail.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

fn group_mission_ids(pkg: &Package, group: &str) -> Vec<String> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Vec::new();
    };
    let mut ids: Vec<String> = Vec::new();
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.ty == "SUB" && meta.mission_group == group {
            ids.push(mission_id);
        }
    }
    ids.sort_by(|a, b| {
        let (na, nb) = (suffix_of(a), suffix_of(b));
        na.cmp(&nb).then_with(|| a.cmp(b))
    });
    ids
}

fn ensure_group(state: &mut PlayerState, pkg: &Package, group: &str) -> Result<usize, RuleError> {
    let ids = group_mission_ids(pkg, group);
    if ids.is_empty() {
        return Ok(0);
    }
    let mut activated = false;
    let mut created = 0;
    for mission_id in &ids {
        if state.contains(&["mission", "missions", "SUB", mission_id.as_str()]) {
            if state_of(state, "SUB", mission_id) >= MISSION_STATE_ACTIVE {
                activated = true;
            }
            continue;
        }
        let Some(meta) = meta_of(pkg, mission_id) else { continue };
        let node_state = if activated {
            MISSION_STATE_LOCKED
        } else {
            activated = true;
            MISSION_STATE_ACTIVE
        };
        if set_node(state, &meta, node_state, 1, 0)? {
            created += 1;
        }
    }
    if let Some(head) = ids.first() {
        if let Some(meta) = meta_of(pkg, head) {
            mark_group(state, &meta, 0)?;
        }
    }
    Ok(created)
}

// —— 势力（mainPower）全员收集（模板 GainTeamChar）——
//
// 归属口径对齐参考实现（kernel/util/team-power.ts + character/team-power.ts）：
// 干员的 mainPower / subPower（NationId/GroupId/TeamId，另兼容直接字段）命中
// handbook_team_table 的 powerId 即视为该势力成员；一个干员可同时属于多个势力
// （国家 / 组织 / 小队）。某势力成员全部拥有 ⇒ 该势力「全员收集达成」。

struct PowerIndex {
    /// powerId → 成员干员 id 列表（只保留 handbook_team_table 里登记、且有成员的势力）。
    members: HashMap<String, Vec<String>>,
}

static POWER_INDEX: Mutex<Option<(usize, Arc<PowerIndex>)>> = Mutex::new(None);

/// 从一个记录里读势力归属（字段名兼容 PowerData 与 CharacterData 直接字段）。
fn power_ids_of(record: &Record<'_>) -> Vec<String> {
    let mut out = Vec::new();
    for field in ["NationId", "GroupId", "TeamId", "PowerId"] {
        if let Some(value) = record.str(field).map(str::trim).filter(|v| !v.is_empty()) {
            out.push(value.to_string());
        }
    }
    out
}

/// 懒建势力成员表（按 package 指针缓存；内容包热更后进程重启即刷新）。
fn power_index(package: &Package) -> Arc<PowerIndex> {
    let key = package as *const Package as usize;
    if let Some((cached, index)) = POWER_INDEX.lock().unwrap().as_ref() {
        if *cached == key {
            return Arc::clone(index);
        }
    }
    let teams = package
        .keys(HANDBOOK_TEAM_TABLE, HANDBOOK_TEAMS_CONTAINER)
        .unwrap_or_default();
    let mut members: HashMap<String, Vec<String>> = HashMap::new();
    for team in teams {
        members.insert(team, Vec::new());
    }
    if let Some(chars) = package.keys(CHARACTER_TABLE, CHARACTER_CONTAINER) {
        for char_id in chars {
            let Some(record) = package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id.as_str())
            else {
                continue;
            };
            let mut ids = power_ids_of(&record);
            if let Some(main) = record.table("MainPower") {
                ids.extend(power_ids_of(&main));
            }
            if let Some(subs) = record.list("SubPower") {
                for index in 0..subs.len() {
                    if let Some(sub) = subs.table(index) {
                        ids.extend(power_ids_of(&sub));
                    }
                }
            }
            ids.sort();
            ids.dedup();
            for id in ids {
                if let Some(list) = members.get_mut(&id) {
                    list.push(char_id.clone());
                }
            }
        }
    }
    members.retain(|_, list| !list.is_empty());
    let index = Arc::new(PowerIndex { members });
    *POWER_INDEX.lock().unwrap() = Some((key, Arc::clone(&index)));
    index
}

/// 当前存档拥有的干员 id 集合。
fn owned_char_ids(state: &mut PlayerState) -> HashSet<String> {
    let mut out = HashSet::new();
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return out;
    };
    for key in keys {
        let char_id = state
            .get(&["troop", "chars", key.as_str()])
            .and_then(|value| value.get("charId").and_then(|id| id.as_str()).map(str::to_string));
        if let Some(char_id) = char_id.filter(|id| !id.is_empty()) {
            out.insert(char_id);
        }
    }
    out
}

/// 当前存档已「全员收集」的势力数（模板 GainTeamChar 的回算口径）。
fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    index
        .members
        .values()
        .filter(|members| members.iter().all(|id| owned.contains(id)))
        .count() as i64
}

/// 因本次获得该干员而「新达成全员收集」的势力数（同一势力只计一次）。
fn newly_completed_powers(state: &mut PlayerState, pkg: &Package, new_char_id: &str) -> i64 {
    let index = power_index(pkg);
    let owned = owned_char_ids(state);
    let mut count = 0;
    for members in index.members.values() {
        if !members.iter().any(|id| id == new_char_id) {
            continue;
        }
        if members.iter().all(|id| owned.contains(id)) {
            count += 1;
        }
    }
    count
}

/// 事件推进：获得干员时，每新达成一个势力的全员收集计 1（模板 GainTeamChar）。
///
/// 语义对齐参考实现 mission/templates/char.ts 的 GainTeamChar 分支：
/// Param[0] 恒为 "0"（占位分支），真实目标是 Param[1]（guide_43=1、guide_48=3）；
/// 官方存档里 progress.target 恒为 1，因此写回时保留该形状、只改 value。
pub fn on_gain_team_char(
    state: &mut PlayerState,
    pkg: &Package,
    char_id: &str,
) -> Result<usize, RuleError> {
    let gained = newly_completed_powers(state, pkg, char_id);
    if gained <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.template != "GainTeamChar" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((stored_target, value)) = progress.first().copied() else {
            continue;
        };
        let cap = int_or(param_at(&meta, 1), 1).max(1);
        if value >= cap {
            continue;
        }
        let next = (value + gained).min(cap);
        if set_team_char_node(state, &meta, stored_target.max(1), next, cap)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 初始化新手 SUB 任务组，并按 unlockCondition 解锁带门槛的 SUB 组。
pub fn sync_sub_missions(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    let sub_keys = state
        .object_keys(&["mission", "missions", "SUB"])
        .unwrap_or_default();
    if sub_keys.is_empty() {
        touched += ensure_group(state, pkg, NEWBIE_SUB_GROUP)?;
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(touched);
    };
    let mut groups: Vec<String> = Vec::new();
    let mut heads: Vec<(String, String)> = Vec::new();
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.ty != "SUB" || meta.mission_group.is_empty() {
            continue;
        }
        if !groups.iter().any(|g| g == &meta.mission_group) {
            groups.push(meta.mission_group.clone());
            heads.push((meta.mission_group.clone(), meta.id.clone()));
        }
    }
    for (group, head_id) in heads {
        if state.contains(&["mission", "missions", "SUB", head_id.as_str()]) {
            continue;
        }
        let Some(head) = meta_of(pkg, &head_id) else { continue };
        let gated = !head.unlock_condition.is_empty() || !head.pre_mission_ids.is_empty();
        if !gated {
            continue;
        }
        if !is_unlocked(state, pkg, &head_id) {
            continue;
        }
        touched += ensure_group(state, pkg, &group)?;
    }
    Ok(touched)
}

// —— 重置与回算 ——

fn day_index(now: i64) -> i64 {
    (now + DAILY_RESET_OFFSET_SECS).div_euclid(86400)
}

fn week_index(now: i64) -> i64 {
    let day = day_index(now);
    // 1970-01-01 是周四（周一=0 的序号 3）。
    let weekday = (day + 3).rem_euclid(7);
    day - weekday
}

fn reset_rewards_flags(state: &mut PlayerState, bucket: &str) -> Result<bool, RuleError> {
    let mut changed = false;
    let point_field = if bucket == "WEEKLY" { "weeklyPoint" } else { "dailyPoint" };
    if state
        .get_i64(&["mission", "missionRewards", point_field])
        .unwrap_or(0)
        != 0
    {
        state.set_i64(&["mission", "missionRewards", point_field], 0)?;
        changed = true;
    }
    let keys = state
        .object_keys(&["mission", "missionRewards", "rewards", bucket])
        .unwrap_or_default();
    for key in keys {
        let claimed = state
            .get_i64(&["mission", "missionRewards", "rewards", bucket, key.as_str()])
            .unwrap_or(0);
        if claimed != 0 {
            state.set_i64(
                &["mission", "missionRewards", "rewards", bucket, key.as_str()],
                0,
            )?;
            changed = true;
        }
    }
    Ok(changed)
}

/// 种子任务的目标值（新播种任务在存档里还没有 progress，`refresh_mission` 只沿用已有目标位）。
///
/// 下标来自内容包实测（日常/周常/特勤周常组用到的模板族）：
/// `CompleteStageAnyType` 的 Param[2] 是要求星数而不是次数，不能取「最大数字」。
fn seed_target(meta: &MissionDef) -> i64 {
    let index = match meta.template.as_str() {
        "CompleteStageAnyType"
        | "StageWithEnemyKill"
        | "EnemyKillInAnyStage"
        | "UpgradeChar"
        | "ReceiveSocialPoint"
        | "BuyShopItem"
        | "GainIntimacy"
        | "ManufactureItem"
        | "DeliveryOrder"
        | "RecoverCharBaseAp"
        | "VisitBuilding"
        | "CostAp"
        | "Rlv2SettleGame" => Some(1usize),
        "NormalGacha" | "StageWithAssistChar" | "CompleteMainStage" => Some(2),
        _ => None,
    };
    if let Some(value) = index
        .and_then(|i| meta.param.get(i))
        .and_then(|raw| raw.trim().parse::<i64>().ok())
    {
        if value > 0 {
            return value;
        }
    }
    // 未知模板：取 Param 里最大正整数（这类模板的参数形状都是「模式, 目标[, …]」）。
    meta.param
        .iter()
        .filter_map(|raw| raw.trim().parse::<i64>().ok())
        .filter(|value| *value > 0)
        .max()
        .unwrap_or(1)
}

/// 新播种任务的节点：链头（无前置）state=2 可见可做，链中 state=1 隐藏。
fn seed_node(meta: &MissionDef) -> Value {
    let state = if meta.pre_mission_ids.is_empty() {
        MISSION_STATE_ACTIVE
    } else {
        MISSION_STATE_LOCKED
    };
    json!({
        "state": state,
        "progress": [{ "target": seed_target(meta), "value": 0 }],
    })
}

/// 整桶重建为初始态（官方周期刷新语义：换组即替换整桶，旧组条目随之删除）。
fn reseed_group_bucket(
    state: &mut PlayerState,
    pkg: &Package,
    bucket: &str,
    mission_ids: &[String],
) -> Result<usize, RuleError> {
    let mut rebuilt = Map::new();
    for id in mission_ids {
        let Some(meta) = meta_of(pkg, id) else { continue };
        rebuilt.insert(id.clone(), seed_node(&meta));
    }
    let rebuilt = Value::Object(rebuilt);
    let changed = state.get(&["mission", "missions", bucket]).as_ref() != Some(&rebuilt);
    state.set_value(&["mission", "missions", bucket], rebuilt)?;
    Ok(usize::from(changed))
}

/// 每日任务播种：换成当前周期的任务组（参考实现 dailyRefresh：删旧组、按链头状态重建）。
fn reseed_daily(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let group = daily_mission_group(pkg, now);
    if group.is_empty() {
        // 数据缺当期周期：不动存档，避免把日常任务整桶清空。
        return Ok(0);
    }
    let ids = load_group(pkg, &group)
        .map(|group| group.mission_ids)
        .unwrap_or_default();
    reseed_group_bucket(state, pkg, "DAILY", &ids)
}

/// 每周任务播种：`MissionTable.Missions` 里全部 WEEKLY 类型任务（参考实现不按组过滤）。
fn reseed_weekly(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut ids = Vec::new();
    for id in keys {
        let Some(meta) = meta_of(pkg, &id) else { continue };
        if meta.ty == WEEKLY_MISSION_TYPE {
            ids.push(id);
        }
    }
    reseed_group_bucket(state, pkg, WEEKLY_MISSION_TYPE, &ids)
}

/// 特勤干员任务板是否已解锁：`SpecialOperatorTable.ConstData.WeeklyTaskBoardUnlock`（实测 main_03-08）。
fn special_operator_board_unlocked(state: &mut PlayerState, pkg: &Package) -> bool {
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return true;
    };
    let Some(const_data) = root.table("ConstData") else {
        return true;
    };
    let Some(stage_id) = const_data.str("WeeklyTaskBoardUnlock") else {
        return true;
    };
    let stage_state = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    let times = state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0);
    times > 0 || stage_state >= 2
}

/// 当前生效的特勤干员周任务 id：`MissionTable.SoCharMissionGroupInfo` 按 StartTs/EndTs 过滤。
fn active_special_operator_weekly_ids(pkg: &Package, now: i64) -> Vec<String> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "SoCharMissionGroupInfo") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in keys {
        let Some(rec) = pkg.record(MISSION_TABLE, "SoCharMissionGroupInfo", &key) else {
            continue;
        };
        let start = rec.i64("StartTs").unwrap_or(0);
        let end = rec.i64("EndTs").unwrap_or(i64::MAX);
        if now < start || now > end {
            continue;
        }
        let Some(list) = rec.list("MissionIds") else {
            continue;
        };
        for i in 0..list.len() {
            let Some(id) = list.str(i) else { continue };
            if meta_of(pkg, id).is_some() {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// 特勤干员周任务播种 / 周重置（任务板未解锁时清空该桶，对齐参考实现）。
fn seed_special_operator_weekly(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reset: bool,
) -> Result<usize, RuleError> {
    if !special_operator_board_unlocked(state, pkg) {
        if state
            .get(&["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE])
            .is_some_and(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        {
            state.set_value(
                &["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE],
                json!({}),
            )?;
            return Ok(1);
        }
        return Ok(0);
    }
    let ids = active_special_operator_weekly_ids(pkg, now);
    if reset {
        return reseed_group_bucket(state, pkg, SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, &ids);
    }
    let mut touched = 0;
    for id in ids {
        if state
            .get(&["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, id.as_str()])
            .is_some()
        {
            continue;
        }
        let Some(meta) = meta_of(pkg, &id) else { continue };
        state.set_value(
            &["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, id.as_str()],
            seed_node(&meta),
        )?;
        touched += 1;
    }
    Ok(touched)
}

/// 特勤干员任务播种（`SpecialOperatorTable.NodeUnlockMissionData`，幂等、不覆盖已有条目）。
fn seed_special_operator(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_MISSION_FIELD) else {
        return Ok(0);
    };
    let mut touched = 0;
    for id in keys {
        if state
            .get(&["mission", "missions", SPECIAL_OPERATOR_MISSION_TYPE, id.as_str()])
            .is_some()
        {
            continue;
        }
        state.set_value(
            &["mission", "missions", SPECIAL_OPERATOR_MISSION_TYPE, id.as_str()],
            json!({ "state": MISSION_STATE_LOCKED, "progress": [] }),
        )?;
        touched += 1;
    }
    Ok(touched)
}

/// 上一次周期刷新时间（官方字段 `status.lastRefreshTs`；0 = 从未刷新）。
fn last_refresh_ts(state: &mut PlayerState) -> i64 {
    state.get_i64(&LAST_REFRESH_PATH).unwrap_or(0)
}

/// 周期刷新（对齐参考实现 refreshTime）：以 `status.lastRefreshTs` 为锚判定跨天/跨周，
/// 跨天重建日常任务桶与日常奖励领取标记，跨周重建周常 + 特勤干员周任务桶并清周奖励标记，
/// 最后把锚点推进到 now（客户端可见，且与买理智额度等其它以该字段判定的逻辑一致），
/// 并在同一次事务里把 `status.lastOnlineTs` 一并推进（官方 refreshTime 同源，社交名片依赖它）。
fn reset_periodic(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let last = last_refresh_ts(state);
    let day_due = last <= 0 || day_index(last) != day_index(now);
    let week_due = last <= 0 || week_index(last) != week_index(now);
    let mut touched = 0;
    if day_due {
        touched += reseed_daily(state, pkg, now)?;
        if reset_rewards_flags(state, "DAILY")? {
            touched += 1;
        }
    }
    if week_due {
        touched += reseed_weekly(state, pkg)?;
        touched += seed_special_operator_weekly(state, pkg, now, true)?;
        if reset_rewards_flags(state, "WEEKLY")? {
            touched += 1;
        }
    } else {
        touched += seed_special_operator_weekly(state, pkg, now, false)?;
    }
    touched += seed_special_operator(state, pkg)?;
    if last != now {
        state.set_i64(&LAST_REFRESH_PATH, now)?;
        // 官方 refreshTime 同一事务写 lastRefreshTs 与 lastOnlineTs（参考实现 timerefresh.lua:155-205）：
        // lastOnlineTs 是社交名片的「最后在线」，也用于参考实现的 60s 刷新节流。
        state.set_i64(&LAST_ONLINE_PATH, now)?;
        touched += 1;
    }
    Ok(touched)
}

fn repair_progress(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for mission_id in ids {
            let Some(meta) = meta_of(pkg, &mission_id) else { continue };
            let node_state = state_of(state, &bucket, &mission_id);
            let progress = progress_of(state, &meta);
            if progress.is_empty() {
                if node_state == MISSION_STATE_CLAIMED {
                    set_node(state, &meta, MISSION_STATE_CLAIMED, 1, 1)?;
                    touched += 1;
                }
                continue;
            }
            // 历史存档里有的任务把同一条 progress 复制了多份（官方是单条）。
            if progress.len() > 1 {
                let first = progress[0];
                if progress.iter().all(|entry| *entry == first) {
                    set_node(state, &meta, node_state.max(1), first.0, first.1)?;
                    touched += 1;
                }
            }
        }
    }
    Ok(touched)
}

fn refresh_active(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        let Some(ids) = state.object_keys(&["mission", "missions", bucket.as_str()]) else {
            continue;
        };
        for mission_id in ids {
            if state_of(state, &bucket, &mission_id) != MISSION_STATE_ACTIVE {
                continue;
            }
            let Some(meta) = meta_of(pkg, &mission_id) else { continue };
            if !is_unlocked(state, pkg, &mission_id) {
                continue;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 登录/同步时刷新：重置、修复、SUB 解锁、进行中任务回算。
pub fn refresh_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    let mut touched = reset_periodic(state, pkg, now)?;
    touched += repair_progress(state, pkg)?;
    let synced = crate::ext::ext_get_i64(state, &SUB_SYNCED_KEY).unwrap_or(0);
    if synced == 0 {
        touched += sync_sub_missions(state, pkg)?;
        crate::ext::ext_set_i64(state, &SUB_SYNCED_KEY, 1)?;
    }
    touched += refresh_active(state, pkg)?;
    Ok(touched)
}

/// 同链下一个任务（后缀 +1，同类型、未领取、已解锁）。
fn next_mission_id(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> Option<String> {
    let (prefix, tail) = mission_id.rsplit_once('_')?;
    let number = tail.parse::<i64>().ok()?;
    let candidate = format!("{prefix}_{}", number + 1);
    let meta = meta_of(pkg, &candidate)?;
    let current = meta_of(pkg, mission_id)?;
    if meta.ty != current.ty {
        return None;
    }
    // 只有还没开始的下一任务才推进；已在进行中（或已领取）的任务保持原状。
    let candidate_state = state_of(state, &meta.ty, &candidate);
    if candidate_state != MISSION_STATE_LOCKED && candidate_state != 0 {
        return None;
    }
    if !is_unlocked(state, pkg, &candidate) {
        return None;
    }
    Some(candidate)
}

/// 战斗结算上下文（live 结算与 WAL 重放共用；字段全部来自 battleStart 凭证 + 战报）。
#[derive(Debug, Clone, Default)]
pub struct BattleMissionCtx {
    pub stage_id: String,
    pub complete_state: i64,
    pub kills: i64,
    pub is_practice: bool,
    pub is_replay: bool,
    pub assist_friend: bool,
    pub auto_replay_cancelled: bool,
    pub campaign: bool,
    pub complete_times: i64,
}

/// 战斗开战事件：消耗理智类任务（CostAp 分支 0，按实际扣除理智累加）。
pub fn on_cost_ap(
    state: &mut PlayerState,
    pkg: &Package,
    ap: i64,
) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CostAp", ap)
}

/// 事件：DIY 房间布置（`DiyComfort`）。
///
/// 内容包参数两种形状：`[0, 目标房间数, 舒适度阈值]` 与 `[1, 累计舒适度目标]`。
/// 分支 0 统计「舒适度达到阈值（Param[2]）的布置次数」，分支 1 累计舒适度；
/// 参考实现把两个分支都写成「累加舒适度、target=Param[1]」，与内容包参数不自洽，此处按数据修正。
pub fn on_diy_comfort(
    state: &mut PlayerState,
    pkg: &Package,
    comfort: i64,
) -> Result<usize, RuleError> {
    if comfort <= 0 {
        return Ok(0);
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if meta.template != "DiyComfort" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        let Some((target, value)) = progress.first().copied() else {
            continue;
        };
        if target <= 0 || value >= target {
            continue;
        }
        let delta = if param_at(&meta, 0) == "0" {
            if comfort >= int_or(param_at(&meta, 2), 1) {
                1
            } else {
                0
            }
        } else {
            comfort
        };
        if delta <= 0 {
            continue;
        }
        let next = (value + delta).min(target);
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件：专精等级结算（`UpgradeSpecialization`）。
///
/// 分支 0 每次结算 +1；分支 1 仅在结算后的等级 >= Param[1] 时 +1。
pub fn on_upgrade_specialization(
    state: &mut PlayerState,
    pkg: &Package,
    level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSpecialization", "0", 1)?;
    if level > 0 {
        touched += add_progress_where(state, pkg, "UpgradeSpecialization", 1, &|meta| {
            param_at(meta, 0) == "1" && level >= int_or(param_at(meta, 1), 1)
        })?;
    }
    Ok(touched)
}

/// 事件：加速订单（`AccelerateOrder`，每次成功加速 +1）。
pub fn on_accelerate_order(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "AccelerateOrder", 1)
}

/// 事件：开启情报分享（`StartInfoShare`，每次 +1）。
pub fn on_start_info_share(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "StartInfoShare", 1)
}

/// 事件：加工站产出副产物（`WorkshopExBonus`，每次触发副产物 +1）。
pub fn on_workshop_ex_bonus(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "WorkshopExBonus", 1)
}

/// 事件：领取全部剿灭突破奖励（`CompleteBreakReward`）。
pub fn on_complete_break_reward(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CompleteBreakReward", 1)
}

/// 战斗结算后推进任务（关卡通关 / 助战 / 代理 / 接管 / 剿灭 / 击杀类模板）。
///
/// 语义对齐参考实现 mission/templates/stage.ts：模板分支由 Param[0] 决定，命中后按
/// 「单场最大值」或「累计 +1」推进，进度不越过 target。
pub fn on_battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    ctx: &BattleMissionCtx,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else { continue };
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let progress = progress_of(state, &meta);
        if progress.is_empty() {
            continue;
        }
        let (cur_target, cur_value) = progress[0];
        let branch = param_at(&meta, 0).to_string();
        let hit: Option<(i64, i64)> = match meta.template.as_str() {
            // 分支 0：指定关卡列表内三星通关各计 1（target = Param[2]）。
            "CompleteStage" if branch == "0" => {
                let joined = param_at(&meta, 1);
                if ctx.complete_state >= 2 && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some((1, int_or(param_at(&meta, 2), 1).max(1)))
                } else {
                    None
                }
            }
            // 分支 2：任意关卡通关状态达到 Param[1] 各计 1（target = Param[2]）。
            "CompleteStage" if branch == "2" => {
                if ctx.complete_state >= int_or(param_at(&meta, 1), 2) {
                    Some((1, int_or(param_at(&meta, 2), 1).max(1)))
                } else {
                    None
                }
            }
            // 分支 3：演习三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "3" => {
                if ctx.is_practice && ctx.complete_state >= 2 {
                    Some((1, int_or(param_at(&meta, 1), 1).max(1)))
                } else {
                    None
                }
            }
            // 分支 4：突袭关（#f#）三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "4" => {
                if ctx.stage_id.contains("#f#") && ctx.complete_state >= 3 {
                    Some((1, int_or(param_at(&meta, 1), 1).max(1)))
                } else {
                    None
                }
            }
            // 文件主线：指定关卡通关次数（Param[1] 关卡、Param[2] 目标）。
            "CompleteMainStage" => {
                if param_at(&meta, 1) == ctx.stage_id && ctx.complete_state >= 2 {
                    Some((1, int_or(param_at(&meta, 2), 1).max(1)))
                } else {
                    None
                }
            }
            "CompleteAnyStage" => {
                let joined = param_at(&meta, 1);
                let need = int_or(param_at(&meta, 2), 2);
                if ctx.complete_state >= need && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some((1, 1))
                } else {
                    None
                }
            }
            // 任意关卡通关（三星/二星都算通关）。
            "CompleteStageAnyType" => {
                if ctx.complete_state >= 2 {
                    Some((1, cur_target.max(1)))
                } else {
                    None
                }
            }
            // 携带助战干员通关（Param[2] 目标场次）。
            "StageWithAssistChar" => {
                if ctx.complete_state >= 2 && ctx.assist_friend {
                    Some((1, int_or(param_at(&meta, 2), 1).max(1)))
                } else {
                    None
                }
            }
            // 代理作战（isReplay）。
            "StageWithReplay" => {
                if ctx.is_replay {
                    Some((1, int_or(param_at(&meta, 1), 1).max(1)))
                } else {
                    None
                }
            }
            // 手动接管代理作战（战报 autoReplayCancelled）。
            "TakeOverReplay" => {
                if ctx.auto_replay_cancelled {
                    Some((1, int_or(param_at(&meta, 1), 1).max(1)))
                } else {
                    None
                }
            }
            // 剿灭作战通关（stageType = CAMPAIGN）。
            "CompleteCampaign" => {
                if ctx.campaign && ctx.complete_state >= 2 {
                    Some((1, int_or(param_at(&meta, 1), 1).max(1)))
                } else {
                    None
                }
            }
            // 指定关卡单场击杀阈值（进度 = 历史单场最大击杀）。
            "StageWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                // 两种数据形状：Param=[0,目标击杀数]（日常：任意关单场击杀）与
                // Param=[0,关卡列表,目标击杀数]（指定关单场击杀）。
                let stage_scope = joined.contains('_');
                let target = if param_at(&meta, 2).is_empty() {
                    int_or(joined, 1).max(1)
                } else {
                    int_or(param_at(&meta, 2), 1).max(1)
                };
                let hit = if stage_scope {
                    joined.split('^').any(|one| one == ctx.stage_id)
                } else {
                    true
                };
                if hit {
                    Some((ctx.kills - cur_value, target))
                } else {
                    None
                }
            }
            // 指定关卡单场击杀阈值（Param=[0, 关卡列表(^), 目标击杀]；进度取单场最大值）。
            "BattleWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                if joined.split('^').any(|one| one == ctx.stage_id) {
                    Some((ctx.kills - cur_value, int_or(param_at(&meta, 2), 1).max(1)))
                } else {
                    None
                }
            }
            // 任意关卡累计击杀。
            "EnemyKillInAnyStage" => Some((ctx.kills, cur_target.max(1))),
            _ => None,
        };
        let Some((delta, target)) = hit else { continue };
        if delta <= 0 && max_only_template(&meta.template) {
            continue;
        }
        let value = if max_only_template(&meta.template) {
            ctx.kills.max(cur_value)
        } else {
            cur_value.saturating_add(delta)
        };
        let value = value.clamp(0, target.max(1));
        if value == cur_value && target == cur_target {
            continue;
        }
        if set_node(state, &meta, MISSION_STATE_ACTIVE, target.max(1), value)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 进度按「单场最大值」而不是累加的模板。
fn max_only_template(template: &str) -> bool {
    matches!(template, "StageWithEnemyKill" | "BattleWithEnemyKill")
}


/// 活动任务定义（ActivityTable.MissionData 的一条）：只取领取所需的 Id 与奖励。
fn activity_mission_rewards(pkg: &Package, mission_id: &str) -> Option<Vec<RewardBundle>> {
    let root = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let list = root.list(ACTIVITY_MISSION_FIELD)?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Id") != Some(mission_id) {
            continue;
        }
        return Some(rewards_of(pkg, &entry));
    }
    None
}

/// 特勤干员任务：SpecialOperatorTable.NodeUnlockMissionData 以任务 id 为键（dict）。
fn is_special_operator_mission(pkg: &Package, mission_id: &str) -> bool {
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return false;
    };
    let Some(list) = root.list(SPECIAL_OPERATOR_MISSION_FIELD) else {
        return false;
    };
    (0..list.len()).any(|index| {
        list.table(index)
            .and_then(|entry| entry.str("Key"))
            .is_some_and(|key| key == mission_id)
    })
}

/// 活动任务的枢纽币同步（对齐参考实现 arkhubSyncMissionCoin）。
///
/// 领取奖励含 `act1arkhub_token_seal` 时，同步累加 `activity.ARK_HUB.act1arkhub.coin`
/// 与 `tshop.shop_act1arkhub.coin`（仅当存档里已有该子树时才写，避免凭空造活动状态）。
fn sync_arkhub_mission_coin(
    state: &mut PlayerState,
    rewards: &[RewardBundle],
) -> Result<(), RuleError> {
    let Some(seal) = rewards
        .iter()
        .find(|reward| reward.id == ARKHUB_MISSION_COIN_ITEM && reward.count > 0)
    else {
        return Ok(());
    };
    let paths: [&[&str]; 2] = [
        &["activity", "ARK_HUB", "act1arkhub", "coin"],
        &["tshop", "shop_act1arkhub", "coin"],
    ];
    for path in paths {
        if !state.contains(&path) {
            continue;
        }
        let current = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, current.saturating_add(seal.count))?;
    }
    Ok(())
}
/// 领取「不在 mission_table 里」的两类任务（对齐参考实现 confirmMission 的兜底分支）。
///
/// - 特勤干员任务（SpecialOperatorTable.NodeUnlockMissionData）：确认只把存档条目置为
///   已领取（state=3），不发奖励——节点解锁由客户端 SpecialOperatorUnlockNode 驱动，
///   任务本身没有 rewards 字段；
/// - 活动任务（ActivityTable.MissionData，如 1arkhubActivity_* / 53sideActivity_*）：
///   发 MissionData.Rewards 并置 state=3；已领取时静默返回（state=3 兼作防重复标记，
///   与 mission_table 任务一致）。
///
/// 两者都不在 mission_table，因此没有 template/进度可回算：这里只做「确认领取」，
/// 不参与进度引擎。
fn confirm_data_only_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if is_special_operator_mission(pkg, mission_id) {
        let key = [
            "mission",
            "missions",
            SPECIAL_OPERATOR_MISSION_TYPE,
            mission_id,
            "state",
        ];
        if state.get_i64(&key).unwrap_or(0) == MISSION_STATE_CLAIMED {
            return Ok(());
        }
        state.set_i64(&key, MISSION_STATE_CLAIMED)?;
        out.changed = true;
        return Ok(());
    }
    let Some(rewards) = activity_mission_rewards(pkg, mission_id) else {
        return Ok(());
    };
    if state_of(state, ACTIVITY_MISSION_TYPE, mission_id) == MISSION_STATE_CLAIMED {
        return Ok(());
    }
    state.set_i64(
        &[
            "mission",
            "missions",
            ACTIVITY_MISSION_TYPE,
            mission_id,
            "state",
        ],
        MISSION_STATE_CLAIMED,
    )?;
    out.changed = true;
    let granted = grant_rewards(state, Some(pkg), now, &rewards)?;
    merge_items(&mut out.items, granted);
    sync_arkhub_mission_coin(state, &rewards)?;
    Ok(())
}

// —— 领取 ——

fn confirm_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let Some(meta) = load_mission(pkg, mission_id) else {
        return confirm_data_only_mission(state, pkg, now, mission_id, out);
    };
    if state_of(state, &meta.ty, mission_id) == MISSION_STATE_CLAIMED {
        return Ok(());
    }
    if !progress_full(state, &meta) {
        return Ok(());
    }
    let target = progress_of(state, &meta)
        .first()
        .map(|(target, _)| *target)
        .unwrap_or(1)
        .max(1);
    set_node(state, &meta, MISSION_STATE_CLAIMED, target, target)?;
    out.changed = true;
    let mut rewards: Vec<RewardBundle> = Vec::new();
    match meta.ty.as_str() {
        "DAILY" | "WEEKLY" => {
            let is_weekly = meta.ty == "WEEKLY";
            let (point_field, type_key, group) = if is_weekly {
                ("weeklyPoint", "WEEKLY", weekly_reward_group(pkg, now))
            } else {
                ("dailyPoint", "DAILY", daily_reward_group(pkg, now))
            };
            let mut points = state
                .get_i64(&["mission", "missionRewards", point_field])
                .unwrap_or(0)
                .saturating_add(meta.periodical_point);
            state.set_i64(&["mission", "missionRewards", point_field], points)?;
            // 逐层达成：按表里「当前组」的 SortIndex 顺序消耗点数，点数不足即停止。
            // 不能只遍历存档里已有的键：新周期第一次领奖时存档还没有当前组的档位。
            let tiers = period_rewards_for_group(pkg, is_weekly, &group, now);
            for (_, reward_def) in tiers {
                let already = state
                    .get_i64(&[
                        "mission",
                        "missionRewards",
                        "rewards",
                        type_key,
                        reward_def.id.as_str(),
                    ])
                    .unwrap_or(0);
                if already != 0 {
                    continue;
                }
                if points < reward_def.cost {
                    break;
                }
                points -= reward_def.cost;
                state.set_i64(&["mission", "missionRewards", point_field], points)?;
                state.set_i64(
                    &[
                        "mission",
                        "missionRewards",
                        "rewards",
                        type_key,
                        reward_def.id.as_str(),
                    ],
                    1,
                )?;
                rewards.extend(reward_def.rewards);
            }
        }
        _ => rewards.extend(meta.rewards),
    }
    let granted = grant_rewards(state, Some(pkg), now, &rewards)?;
    merge_items(&mut out.items, granted);
    // 同链下一个任务置为进行中并立即回算一次（保留存档里已有的目标值）。
    if let Some(next) = next_mission_id(state, pkg, mission_id) {
        if let Some(next_meta) = meta_of(pkg, &next) {
            let target = progress_of(state, &next_meta)
                .first()
                .map(|(target, _)| *target)
                .unwrap_or_else(|| {
                    int_or(next_meta.param.get(1).map(String::as_str).unwrap_or("1"), 1)
                })
                .max(1);
            if set_node(state, &next_meta, MISSION_STATE_ACTIVE, target, 0)? {
                refresh_mission(state, pkg, &next_meta)?;
            }
        }
    }
    if meta.have_sub_mission_to_unlock {
        sync_sub_missions(state, pkg)?;
    }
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
///
/// 单条失败不中断整批：参考实现 `collectConfirmedMissionItems` 对每条 try/catch
/// （未达成/已领取都静默跳过），批量端点的语义是「能领多少领多少」，
/// 不能因为某一条触发规则错误就整批失败、让其余已完成任务领不到奖励。
pub fn confirm_mission_list(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: skip failed mission");
        }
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
        let Some(meta) = meta_of(pkg, mission_id) else {
            return Ok(out);
        };
        if state_of(state, &meta.ty, mission_id) < MISSION_STATE_CLAIMED {
            return Ok(out);
        }
    }
    let granted = grant_rewards(state, Some(pkg), now, &group.rewards)?;
    state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    merge_items(&mut out.items, granted);
    out.changed = true;
    Ok(out)
}

/// /mission/confirmMultiGroupMissionList（先逐条确认任务、再逐组领取）。
///
/// 官服抓包（参考实现 mission-batch.ts 记录 R-1786877191677-0085）显示客户端此端点
/// 实际传 `missionIds`；旧实现只读 `missionGroupIds` 并按任务组处理，导致批量领取空转。
/// 语义对齐参考实现 `collectMultiGroupMissionItems`：
/// - `mission_ids` 先逐条 confirm（单条失败不中断）；
/// - `group_ids` 再逐组 confirm（组奖励直接入账，不并入响应 items——官方
///   ConfirmMissionGroup 响应不返回 items，客户端靠 delta 刷新）；
/// - 响应 items 只含任务奖励（与参考实现一致）。
pub fn confirm_multi_group_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMultiGroupMissionList: skip failed mission");
        }
    }
    for group_id in group_ids {
        match confirm_mission_group(state, pkg, now, group_id) {
            Ok(group_outcome) => out.changed |= group_outcome.changed,
            Err(err) => {
                tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: skip failed group");
            }
        }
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
        // 已领取：把奖励内容原样回显（客户端据此停止重试，不重复发货）。
        let granted = reward_def
            .rewards
            .iter()
            .map(|bundle| GrantedItem {
                id: bundle.id.clone(),
                count: bundle.count,
                ty: bundle.item_type.clone(),
            })
            .collect::<Vec<_>>();
        merge_items(&mut out.items, granted);
        return Ok(out);
    }
    let points = state
        .get_i64(&["mission", "missionRewards", point_field])
        .unwrap_or(0);
    if points < reward_def.cost {
        return Ok(out);
    }
    state.set_i64(
        &["mission", "missionRewards", point_field],
        points - reward_def.cost,
    )?;
    state.set_i64(
        &["mission", "missionRewards", "rewards", type_key, reward_id],
        1,
    )?;
    let granted = grant_rewards(state, Some(pkg), now, &reward_def.rewards)?;
    merge_items(&mut out.items, granted);
    out.changed = true;
    Ok(out)
}