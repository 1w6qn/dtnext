//! 任务进度、领取与周期奖励。`mission_table` 的任务类型决定存档分组。
//!
//! 事件累计允许超过目标，状态回算保留已有的超额进度。目标参数因模板而异，
//! [`target_of`] 的取值已与内容包 1208 条任务及官服存档 477 个节点核对。
//! 前置任务领取与关卡通关都可能解锁后继，主线缺少显式前置时按编号排序。
//! 每日和每周任务以 `status.lastRefreshTs` 为锚，在本地 04:00 换期。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

use dtnext_data::{Package, Record};
use dtnext_state::{ObjectStamp, PlayerState};
use serde_json::{json, Map, Value};

use crate::reset::{game_day_key, game_week_key, weekday_from_game_day};
use crate::grant::{merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};
use super::str_list;

mod activity_claims;
mod battle;
mod claims;
mod deepsea;
mod definitions;
mod evaluation;
mod events;
mod faction;
mod special_operator;

pub use definitions::{
    daily_mission_group, daily_reward_group, GroupDef, load_group, load_mission,
    load_period_reward, MissionDef, PeriodRewardDef, weekly_reward_group,
};
use definitions::{
    meta_from_record, meta_of, param_at, period_rewards_for_group, RewardPeriod, rewards_of,
    target_of,
};
use claims::grant_mission_rewards;
pub use claims::{
    auto_confirm_missions, auto_confirm_missions_v2, confirm_mission, confirm_mission_group,
    confirm_mission_group_v2, confirm_mission_list, confirm_mission_list_atomic,
    confirm_multi_group_missions, confirm_multi_group_missions_atomic, confirm_single_mission,
    exchange_mission_rewards, exchange_mission_rewards_v2,
};
pub use activity_claims::{ActivityClaim, confirm_activity_missions};
use activity_claims::{
    activity_claim_ids, confirm_activity_group, confirm_activity_ids, confirm_data_only_mission,
    confirm_loaded_activity_mission, DuplicateIds,
};
use evaluation::{diy_comfort_value, evaluate_value};
pub use events::{
    add_progress_branch, on_accelerate_order, on_boost_potential, on_change_squad_name,
    on_char_upgrade, on_complete_break_reward, on_delivery_order, on_diy_comfort,
    on_edit_business_card, on_evolve_char, on_gain_intimacy, on_manufacture_settle,
    on_receive_social_point, on_recover_char_base_ap, on_recruit_start, on_send_clue,
    on_set_assist_char_list, on_set_building_assist, on_shop_purchase, on_squad_formation,
    on_start_info_share, on_upgrade_skill, on_upgrade_specialization, on_visit_building,
    on_workshop_ex_bonus, on_workshop_synthesis,
};
use events::advance_collection_branch;
pub(crate) use events::{
    on_act3d0_draw, on_act3d0_obsidian_gain, on_act3d0_recruit_finished,
    on_collection_char_training, on_collection_dorm_entry, on_collection_recruit_finished,
    on_periodic_recruit_finished, refresh_growth_counts,
};
pub use battle::{
    BattleMissionCtx, on_battle_finish, on_battle_finish_with_enemy_stats, on_cost_ap,
    on_stage_cleared,
};
pub(crate) use battle::{
    CollectionBattle, on_act3d0_battle, on_act3d0_enemy_kills, on_collection_battle,
};
use faction::{completed_power_count, power_ids_of};
pub use faction::on_gain_team_char;
use special_operator::{
    active_special_operator_weekly_ids, seed_special_operator, seed_special_operator_weekly,
    special_operator_board_unlocked, special_operator_mission, SPECIAL_OPERATOR_MISSION_TYPE,
};
pub(crate) use special_operator::{
    on_rlv2_settled, owned_special_operators, special_training_completed, sync_special_training,
    sync_special_weekly,
};
pub(crate) use deepsea::{
    activity_battle_event_count, deepsea_mission_ready, DeepSeaBattleMissionCtx,
    on_deepsea_battle_finish, on_deepsea_coin_gain, refresh_deepsea_missions,
};
use deepsea::{activity_stage_condition, deepsea_stat_count};

#[path = "mission_rewards_v2.rs"]
mod mission_rewards_v2;
mod act3d0_daily;
mod act5d0;
mod guide_v3;
mod halfidle;
mod act11d0;
mod act9d0;
mod default_activity;
mod act19side;
mod act24side;
mod act27side;
mod act20side;
mod act21side;
mod act25side;
mod act29side;
mod act32side;
mod act36side;
mod act42side;
mod act44side;
mod act45side;
mod stage_clear;
mod act53side;
mod act54side;
mod act55side;
pub mod main_buff;
mod mainss;
pub mod mission_only;
pub mod collection;
mod boss_rush;
pub(crate) mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;
pub(crate) mod interlock;

use stage_clear::StageMissionActivity;
pub use stage_clear::refresh_firework_missions;
pub(crate) use stage_clear::{record_act46side_battle, record_firework_battle, refresh_act46side_missions};

pub(crate) use act5d0::record_act5d0_battle;
pub use act5d0::refresh_act5d0;
pub(crate) use act11d0::{record_wolumonde_battle, WolumondeBattle};
pub use act9d0::{record_act9d0_battle, refresh_act9d0_missions};
pub use default_activity::refresh as refresh_default_activity_missions;
pub(crate) use default_activity::record_battle as record_default_activity_battle;
pub(crate) use act24side::{record_act24side_battle, refresh_act24side_missions};
pub(crate) use act27side::{record_act27side_battle, refresh_act27side_missions, Act27sideBattle};
pub use act11d0::refresh_wolumonde;
pub(crate) use act19side::{record_act19side_battle, refresh_act19side_missions};
pub(crate) use act20side::{
    record_act20side, record_act20side_battle, refresh_act20side, Act20sideBattle, Act20sideEvent,
};
pub(crate) use act21side::{record_siracusano_battle, SiracusanoBattle};
pub use act21side::refresh_siracusano;
pub(crate) use act25side::record_lone_trail_battle;
pub use act25side::refresh_lone_trail;
pub(crate) use act29side::{
    act29side_reward_edition, record_act29side_battle, refresh_act29side_missions,
    refresh_tuning_missions, saved_tuning_completions,
};
pub(crate) use act32side::record_act32side_battle;
pub use act32side::refresh_act32side_missions;
pub(crate) use act36side::{record_act36side_clear, refresh_act36side_missions};
pub(crate) use act42side::{record_gunsmith_battle, refresh_gunsmith_missions};
pub(crate) use act44side::record_informant_battle;
pub use act44side::refresh_informant;
pub(crate) use act45side::record_act45side_battle;
pub use act45side::refresh_act45side_missions;
pub(crate) use act53side::refresh as refresh_arkodc_missions;
pub(crate) use act54side::refresh_act54side_missions;
pub(crate) use act55side::advance_act55side_missions;
pub use act55side::refresh_act55side_missions;
pub(crate) use boss_rush::{refresh_boss_rush_missions, record_boss_rush_battle, BossRushBattleMissionCtx};
pub(crate) use halfidle::refresh as refresh_halfidle_missions;
pub(crate) use multiplay_v3::{
    multiplay_v3_medal_progress, record_multiplay_v3_battle, refresh_multiplay_v3_missions,
};
pub(crate) use multiplay_verify2::{
    multiplay_verify2_medal_progress, refresh_multiplay_verify2_missions,
};
pub(crate) use mainss::advance_mainss_missions;
pub(crate) use mainss::refresh_mainss_permanent_missions;
pub use mainss::refresh_mainss_missions;

const MISSION_TABLE: &str = "mission_table";
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_MISSION_FIELD: &str = "MissionData";
const ACTIVITY_MISSION_TYPE: &str = "ACTIVITY";
const MISSION_TYPE_ENUM: &str = "enum__Torappu_MissionType";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTER_CONTAINER: &str = "Characters";
const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 内容包的 Profession 是整数枚举，如阿米娅的 32 对应 CASTER。
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";

pub const MISSION_STATE_LOCKED: i64 = 1;
pub const MISSION_STATE_ACTIVE: i64 = 2;
pub const MISSION_STATE_CLAIMED: i64 = 3;

/// 新手任务组（SUB 桶为空时初始化）。
const NEWBIE_SUB_GROUP: &str = "sub_g_1";
const WEEKLY_MISSION_TYPE: &str = "WEEKLY";
/// 特勤干员周任务桶名（独立于 MissionGroups 周期组，来自 SoCharMissionGroupInfo）。
const SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE: &str = "SPECIAL_OPERATOR_WEEKLY";
const LAST_REFRESH_PATH: [&str; 2] = ["status", "lastRefreshTs"];
/// 官服同一会话内连续同步时，名片的最后在线时间保持不变。
const LAST_ONLINE_PATH: [&str; 2] = ["status", "lastOnlineTs"];
/// 客户端战斗加密 key 字段：官服存档里恒等于 lastOnlineTs（登录时刻），会话内同步不推进。
const PUSH_FLAGS_STATUS_PATH: [&str; 2] = ["pushFlags", "status"];
/// 官服每隔 10 秒连续同步 36 次未变，隔夜重登后更新。60 秒取自参考实现的刷新节流，实际阈值未知。
const SESSION_GAP_SECONDS: i64 = 60;

#[derive(Debug, Clone, Default)]
pub struct MissionOutcome {
    pub items: Vec<GrantedItem>,
    /// TemplateActivityConfirmMissionResponse.items（RewardItemModel），逐次保留 CHAR 的真实结果。
    pub reward_items: Vec<Value>,
    /// ConfirmMissionGroupResponse.items（MissionGroupRewards），保留实际干员获取结果。
    pub group_rewards: Vec<Value>,
    pub changed: bool,
}

fn state_path<'a>(bucket: &'a str, mission_id: &'a str) -> [&'a str; 4] {
    ["mission", "missions", bucket, mission_id]
}

fn state_of(state: &mut PlayerState, bucket: &str, mission_id: &str) -> i64 {
    let path = state_path(bucket, mission_id);
    state
        .get_i64(&[path[0], path[1], path[2], path[3], "state"])
        .unwrap_or(0)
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

pub fn is_unlocked(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> bool {
    let Some(meta) = meta_of(pkg, mission_id) else {
        return false;
    };
    conditions_met(state, pkg, &meta)
}

// 旧日常组没有前置。解锁判定不需要展开整组的成员和奖励。
fn group_dependency<'a>(pkg: &'a Package, group: &str) -> Option<&'a str> {
    pkg.record(MISSION_TABLE, "MissionGroups", group)?
        .str("PreMissionGroup")
        .filter(|id| !id.is_empty())
}

fn conditions_met(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    // MAIN 的顺序、SUB 的出现与 GUIDE 的阶段都在组级前置中，不能只检查任务级前置。
    // ACTIVITY / SPECIAL_OPERATOR 使用各自内容表，不借用 MissionTable 的组命名空间。
    let independent = matches!(
        meta.ty.as_str(),
        ACTIVITY_MISSION_TYPE | SPECIAL_OPERATOR_MISSION_TYPE
    );
    if !independent
        && !meta.mission_group.is_empty()
        && group_dependency(pkg, &meta.mission_group)
            .is_some_and(|id| state.get_i64(&["mission", "missionGroups", id]) != Some(1))
    {
        return false;
    }
    for pre in &meta.pre_mission_ids {
        let phase = if independent {
            // 这两张数据表不在 MissionTable 的类型枚举中；前置留在各自的存档桶。
            state_of(state, &meta.ty, pre)
        } else if let Some(row) = pkg.record(MISSION_TABLE, "Missions", pre) {
            let bucket = pkg.enum_name(MISSION_TYPE_ENUM, row.i64("Type").unwrap_or(0)).unwrap_or("NONE");
            state_of(state, bucket, pre)
        } else {
            let Some(pre_meta) = act3d0_daily::mission(pre) else {
                return false;
            };
            state_of(state, &pre_meta.ty, pre)
        };
        if phase != MISSION_STATE_CLAIMED {
            return false;
        }
    }
    if !meta.unlock_condition.is_empty() && meta.unlock_condition != "StageCondition" {
        return false;
    }
    if meta.unlock_condition == "StageCondition" {
        if meta.unlock_param.len() < 2 {
            return false;
        }
        let min_state = int_or(&meta.unlock_param[0], 1);
        let stage_id = &meta.unlock_param[1];
        if stage_state(state, stage_id) < min_state {
            return false;
        }
    }
    true
}

fn ensure_group_marker(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let path = ["mission", "missionGroups", id];
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    Ok(())
}

fn group_unlocked(state: &mut PlayerState, group: &GroupDef) -> bool {
    group.pre_mission_group.is_empty()
        || state.get_i64(&["mission", "missionGroups", &group.pre_mission_group]) == Some(1)
}

fn group_tasks_claimed(state: &mut PlayerState, pkg: &Package, group: &GroupDef) -> bool {
    !group.mission_ids.is_empty()
        && group.mission_ids.iter().all(|id| {
            meta_of(pkg, id)
                .is_some_and(|meta| state_of(state, &meta.ty, id) == MISSION_STATE_CLAIMED)
        })
}

/// 没有独立组奖励的组，在组内所有任务领取后自动完成；有奖励的 GUIDE 组仍须显式领奖。
fn complete_rewardless_group(
    state: &mut PlayerState,
    pkg: &Package,
    group_id: &str,
) -> Result<bool, RuleError> {
    let Some(group) = load_group(pkg, group_id) else {
        return Ok(false);
    };
    if !group.rewards.is_empty() || !group_tasks_claimed(state, pkg, &group) {
        return Ok(false);
    }
    Ok(state.set_i64(&["mission", "missionGroups", group_id], 1)?)
}

#[derive(Default)]
struct GroupRefreshIndex {
    rewardless: Vec<RewardlessGroup>,
    main_ids: Vec<String>,
    main_roots: Vec<(String, GroupDef)>,
}

struct RewardlessGroup {
    id: String,
    members: Vec<(String, String)>,
}

fn group_refresh_index(pkg: &Package) -> Arc<GroupRefreshIndex> {
    pkg.cached_projection(|| {
        let mut index = GroupRefreshIndex::default();
        for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
            let Some(group) = load_group(pkg, &id) else { continue };
            if group.rewards.is_empty() && !group.mission_ids.is_empty() {
                // 成员缺少定义时，整组都不能自动完成。
                let members = group.mission_ids.iter()
                    .map(|task| meta_of(pkg, task).map(|meta| (meta.ty, task.clone())))
                    .collect::<Option<Vec<_>>>();
                if let Some(members) = members {
                    index.rewardless.push(RewardlessGroup { id: id.clone(), members });
                }
            }
            if group.ty == "MAIN" {
                index.main_ids.push(id.clone());
                if group.pre_mission_group.is_empty() {
                    index.main_roots.push((id, group));
                }
            }
        }
        index
    })
}

/// 导入旧档可能已有全部领取状态，却缺少无奖励组完成标记。只补标记，不补发奖励。
fn repair_completed_groups(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    for group in &group_refresh_index(pkg).rewardless {
        let path = ["mission", "missionGroups", &group.id];
        if state.get_i64(&path) != Some(1)
            && group.members.iter().all(|(ty, id)| state_of(state, ty, id) == MISSION_STATE_CLAIMED)
            && state.set_i64(&path, 1)?
        {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 组奖励领取标记的键：`missionGroup` 缺省时退化为任务 id（与官方 `missionGroups` 一致）。
fn group_key_of(meta: &MissionDef) -> &str {
    if meta.mission_group.is_empty() {
        meta.id.as_str()
    } else {
        meta.mission_group.as_str()
    }
}

fn progress_entries(
    state: &mut PlayerState,
    bucket: &str,
    id: &str,
) -> impl ExactSizeIterator<Item = (i64, i64)> {
    let entries = match state.get(&["mission", "missions", bucket, id, "progress"]) {
        Some(Value::Array(entries)) => entries,
        _ => Vec::new(),
    };
    entries.into_iter().map(|entry| {
        (
            entry.get("target").and_then(Value::as_i64).unwrap_or(0),
            entry.get("value").and_then(Value::as_i64).unwrap_or(0),
        )
    })
}

fn first_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<(i64, i64)> {
    progress_entries(state, &meta.ty, &meta.id).next()
}

fn saved_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    first_progress(state, meta).map_or(0, |(_, value)| value)
}

fn progress_full(state: &mut PlayerState, meta: &MissionDef) -> bool {
    let mut progress = progress_entries(state, &meta.ty, &meta.id);
    progress.len() > 0
        && progress.all(|(target, value)| MissionTarget::new(meta, target).reached(value))
}

fn mark_claimed(state: &mut PlayerState, bucket: &str, id: &str) -> Result<(), RuleError> {
    state.set_i64(&["mission", "missions", bucket, id, "state"], MISSION_STATE_CLAIMED)?;
    Ok(())
}

struct MissionTarget {
    display: i64,
    team_requirement: Option<i64>,
}

impl MissionTarget {
    fn new(meta: &MissionDef, display: i64) -> Self {
        if meta.template == "GainTeamChar" {
            // 官服 guide_48 完成时 value=3、target=1。势力数按 Param[1] 封顶并判定领奖。
            Self {
                display: 1,
                team_requirement: Some(int_or(param_at(meta, 1), 1).max(1)),
            }
        } else {
            Self {
                display,
                team_requirement: None,
            }
        }
    }

    fn required(&self) -> i64 {
        self.team_requirement.unwrap_or(self.display)
    }

    fn reached(&self, value: i64) -> bool {
        let required = self.required();
        required > 0 && value >= required
    }
}

/// 写任务节点：state + 单条 progress（官方结构；历史存档里被复制成 29 条的脏数据也归一）。
fn set_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let target = MissionTarget::new(meta, target.max(1));
    write_mission_node(
        state, &meta.ty, &meta.id, node_state, target.display, value.clamp(0, target.required()),
    )
}

fn write_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let target = MissionTarget::new(meta, target);
    let value = target.team_requirement.map_or(value, |cap| value.clamp(0, cap));
    write_mission_node(state, &meta.ty, &meta.id, node_state, target.display, value)
}

fn mission_node(node_state: i64, target: i64, value: i64) -> Value {
    json!({
        "state": node_state,
        "progress": [{ "target": target, "value": value }],
    })
}

/// 只识别完整的单目标 0/1 节点。额外字段和旧格式仍走原值比较与修复。
fn binary_progress(row: &dtnext_state::ObjectRow<'_>, phase: i64) -> Option<i64> {
    static PROGRESS: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
    if row.field_count() != Some(2) || row.get_i64("state") != Some(phase) {
        return None;
    }
    let raw = row.array_json("progress")?;
    let values = PROGRESS.get_or_init(|| [0, 1].map(|value| {
        serde_json::to_vec(&mission_node(MISSION_STATE_ACTIVE, 1, value)["progress"])
            .expect("numeric mission progress")
    }));
    values.iter().position(|progress| progress == raw).map(|value| value as i64)
}

pub(crate) fn write_mission_node(
    state: &mut PlayerState,
    bucket: &str,
    mission_id: &str,
    node_state: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let node = mission_node(node_state, target, value);
    let path = state_path(bucket, mission_id);
    let current = state.get(&path);
    if current.as_ref() == Some(&node) {
        return Ok(false);
    }
    state.set_value(&path, node)?;
    Ok(true)
}

pub(crate) fn act13side_mission_progress(state: &mut PlayerState, id: &str) -> (i64, i64) {
    let status = state_of(state, ACTIVITY_MISSION_TYPE, id);
    let value = progress_entries(state, ACTIVITY_MISSION_TYPE, id)
        .next()
        .map_or(0, |(_, value)| value);
    (status, value)
}

pub(crate) fn write_act13side_mission(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    write_mission_node(state, ACTIVITY_MISSION_TYPE, id, status, target, value.clamp(0, target))
}

/// 任务达标后仍处于可领取状态，确认领取时才发奖并置为已领取。
fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE {
        return Ok(false);
    }
    let value = evaluate_value(state, pkg, meta);
    if value < 0 {
        return Ok(false);
    }
    let Some((_, stored_value)) = first_progress(state, meta) else {
        return Ok(false);
    };
    // 官方进度只增不减：真实档存在 value > target 的超额样本（guide_34 = 12/1、
    // guide_66 = 22795/500、sub_15 = 3/1），回算不得把已存档的大值写小。
    let value = value.max(stored_value).max(0);
    let target = target_of(meta);
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?;
    Ok(MissionTarget::new(meta, target).reached(value))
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
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != template {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let Some((target, value)) = first_progress(state, &meta) else {
            continue;
        };
        let required = MissionTarget::new(&meta, target).required();
        if required <= 0 || (value >= required && !periodic_counter_pending(pkg, &meta, value)) {
            continue;
        }
        // 官方事件累加不夹到 target：真实档在 value > target 的样本（guide_66 = 22795/500），
        // 一次事件可能带来超过目标的增量（逐干员/整批结算），夹取会导致存档形状与官服不一致。
        let next = value.saturating_add(delta);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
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
    let mut touched = 0;
    if template != "NormalGacha" {
        let now = last_refresh_ts(state);
        touched += act3d0_daily::advance(state, pkg, now, template, delta, accept)?;
    }
    for mission_id in pkg.keys(MISSION_TABLE, "Missions").unwrap_or_default() {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != template || meta.mission_group == act3d0_daily::GROUP {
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
        let Some((target, value)) = first_progress(state, &meta) else {
            continue;
        };
        let required = MissionTarget::new(&meta, target).required();
        if required <= 0 || (value >= required && !periodic_counter_pending(pkg, &meta, value)) {
            continue;
        }
        // 同 add_progress：官方事件累加不夹到 target（真实档存在超额样本）。
        let next = value.saturating_add(delta);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

// —— 任务组（SUB 新手任务链）——

fn suffix_of(mission_id: &str) -> i64 {
    mission_id
        .rsplit_once('_')
        .and_then(|(_, tail)| tail.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

fn ensure_group(state: &mut PlayerState, pkg: &Package, group: &str) -> Result<usize, RuleError> {
    // 已完成组的任务可能已在历史清理/导入时移除；完成标记阻止重新生成可领奖节点。
    if state.get_i64(&["mission", "missionGroups", group]) == Some(1) {
        return Ok(0);
    }
    let Some(def) = load_group(pkg, group) else {
        return Ok(0);
    };
    if !group_unlocked(state, &def) {
        return Ok(0);
    }
    let index = mission_refresh_index(pkg);
    let Some(SubGroup { ids, .. }) = index.groups.get(group) else {
        return Ok(0);
    };
    let mut created = 0;
    for mission_id in ids {
        if state.contains(&["mission", "missions", "SUB", mission_id.as_str()]) {
            continue;
        }
        let Some(meta) = index.definitions.get(mission_id) else {
            continue;
        };
        // 一组可以有多个并行链头/后继。可见性由表中的前置和关卡条件决定，
        // 不能把数字后缀顺序当作一条串行链（如 sub_7 与 sub_8 同时开放）。
        let node_state = if conditions_met(state, pkg, meta) {
            MISSION_STATE_ACTIVE
        } else {
            MISSION_STATE_LOCKED
        };
        // 目标位按内容包口径（组内既有「满足即完成」也有「N 次/N 名」型任务，
        // 真实档 sub_13 target=2、sub_25 target=5、sub_163 target=2）。
        if set_node(state, meta, node_state, target_of(meta), 0)? {
            created += 1;
        }
        if node_state == MISSION_STATE_ACTIVE {
            refresh_mission(state, pkg, meta)?;
        }
    }
    if let Some(head) = ids.first() {
        if let Some(meta) = index.definitions.get(head) {
            // 组奖励领取标记：只在缺失时补 0；已有 1（已领过）不回退。
            let group_key = group_key_of(meta);
            if state
                .get_i64(&["mission", "missionGroups", group_key])
                .is_none()
            {
                state.set_i64(&["mission", "missionGroups", group_key], 0)?;
            }
        }
    }
    Ok(created)
}

/// 已领取 GUIDE 组奖励后，下一组整组开放；缺失节点才播种，既有历史状态不重建。
fn seed_following_guide_groups(
    state: &mut PlayerState,
    pkg: &Package,
    completed_group: &str,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    for id in pkg.keys(MISSION_TABLE, "MissionGroups").unwrap_or_default() {
        let Some(group) = load_group(pkg, &id) else {
            continue;
        };
        if group.ty != "GUIDE"
            || group.pre_mission_group != completed_group
            || !group_unlocked(state, &group)
            || state.get_i64(&["mission", "missionGroups", &id]) == Some(1)
        {
            continue;
        }
        for mission_id in &group.mission_ids {
            let Some(meta) = meta_of(pkg, mission_id) else {
                continue;
            };
            if state.contains(&state_path(&meta.ty, mission_id)) {
                continue;
            }
            let holding = if is_unlocked(state, pkg, mission_id) {
                MISSION_STATE_ACTIVE
            } else {
                MISSION_STATE_LOCKED
            };
            if set_node(state, &meta, holding, target_of(&meta), 0)? {
                touched += 1;
            }
            if holding == MISSION_STATE_ACTIVE {
                refresh_mission(state, pkg, &meta)?;
            }
        }
        ensure_group_marker(state, &id)?;
    }
    Ok(touched)
}

// —— 势力（mainPower）全员收集（模板 GainTeamChar）——
//
// 周期任务的前置控制领取顺序，不是下一档的计数起点。只串联同组同条件、
// 唯一前置且阈值递增的累计任务；独立活动与按场取最大值的模板不参与。
fn periodic_counter_slot(meta: &MissionDef) -> Option<usize> {
    if !matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE)
        || meta.mission_group.is_empty()
        || meta.mission_group == act3d0_daily::GROUP
    {
        return None;
    }
    match meta.template.as_str() {
        "NormalGacha" => Some(2),
        "CompleteStageAnyType" | "EnemyKillInAnyStage" | "BuyShopItem" | "DeliveryOrder"
        | "GainIntimacy" | "ManufactureItem" | "RecoverCharBaseAp" => Some(1),
        "StageWithEnemyKill" if meta.param.len() == 2 => Some(1),
        _ => None,
    }
}

fn periodic_predecessor<'a>(
    meta: &MissionDef,
    definitions: &'a HashMap<String, Arc<MissionDef>>,
) -> Option<&'a MissionDef> {
    let [id] = meta.pre_mission_ids.as_slice() else { return None };
    let slot = periodic_counter_slot(meta)?;
    let prior = definitions.get(id)?;
    (prior.ty == meta.ty && prior.mission_group == meta.mission_group
        && prior.template == meta.template && prior.param.len() == meta.param.len()
        && prior.param.iter().zip(&meta.param).enumerate().all(|(i, (a, b))| i == slot || a == b)
        && target_of(prior) < target_of(meta))
        .then_some(prior)
}

fn periodic_counter_pending(pkg: &Package, meta: &MissionDef, value: i64) -> bool {
    periodic_counter_slot(meta).is_some()
        && mission_refresh_index(pkg).periodic_limits.get(&meta.id).is_some_and(|limit| value < *limit)
}

/// 建立支线组时已经读取全部任务，保留定义供登录刷新复用。
/// 成员按数字后缀排序，首项为组头。
struct MissionRefreshIndex {
    definitions: HashMap<String, Arc<MissionDef>>,
    periodic_limits: HashMap<String, i64>,
    groups: std::collections::BTreeMap<String, SubGroup>,
}

#[derive(Default)]
struct SubGroup {
    ids: Vec<String>,
    gated_head: Option<Arc<MissionDef>>,
}

fn mission_refresh_index(pkg: &Package) -> Arc<MissionRefreshIndex> {
    pkg.cached_projection(|| {
        let mut definitions = HashMap::new();
        let mut groups = std::collections::BTreeMap::<String, SubGroup>::new();
        for mission_id in pkg.keys(MISSION_TABLE, "Missions").unwrap_or_default() {
            let Some(meta) = meta_of(pkg, &mission_id) else {
                continue;
            };
            if meta.ty == "SUB" && !meta.mission_group.is_empty() {
                groups.entry(meta.mission_group.clone()).or_default().ids.push(mission_id.clone());
            }
            definitions.insert(mission_id, Arc::new(meta));
        }
        for (group, SubGroup { ids, gated_head }) in &mut groups {
            ids.sort_by(|a, b| suffix_of(a).cmp(&suffix_of(b)).then_with(|| a.cmp(b)));
            *gated_head = ids.first().and_then(|id| definitions.get(id)).cloned().filter(|head| {
                !head.unlock_condition.is_empty()
                    || !head.pre_mission_ids.is_empty()
                    || group_dependency(pkg, group).is_some()
            });
        }
        // 延后领取时，链头仍需记录后续各档所需的累计量。按目标递减传播，不依赖任务 ID 排序。
        let mut chain: Vec<_> = definitions.values()
            .filter_map(|meta| periodic_predecessor(meta, &definitions).map(|prior| (meta, prior)))
            .collect();
        chain.sort_by_key(|(meta, _)| std::cmp::Reverse(target_of(meta)));
        let mut periodic_limits = HashMap::<String, i64>::new();
        for (meta, prior) in chain {
            let limit = periodic_limits.get(&meta.id).copied().unwrap_or_else(|| target_of(meta));
            periodic_limits.entry(prior.id.clone()).and_modify(|v| *v = (*v).max(limit)).or_insert(limit);
        }
        MissionRefreshIndex { definitions, groups, periodic_limits }
    })
}

impl MissionRefreshIndex {
    fn candidates(
        &self,
        state: &mut PlayerState,
        bucket: &str,
        phase: Option<i64>,
    ) -> Vec<(Arc<str>, Arc<MissionDef>)> {
        let mut tasks = Vec::new();
        if let Some(rows) = state.object_rows(&["mission", "missions", bucket]) {
            for (id, row) in rows {
                if phase.is_some_and(|expected| row.get_i64("state") != Some(expected)) {
                    continue;
                }
                // 特勤训练等独立任务表不参与通用回算。旧日常别名仍按存档键排序和读状态。
                let meta = self.definitions.get(id.as_ref()).cloned()
                    .or_else(|| act3d0_daily::mission(id).map(Arc::new));
                if let Some(meta) = meta {
                    tasks.push((Arc::clone(id), meta));
                }
            }
        }
        tasks.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        tasks
    }
}

/// 同步新开的支线组，并补齐已打开但缺失成员的组，不覆盖已有进度。
pub fn sync_sub_missions(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    let existing: HashSet<_> = state
        .object_keys(&["mission", "missions", "SUB"])
        .unwrap_or_default()
        .into_iter()
        .collect();
    if existing.is_empty() {
        touched += ensure_group(state, pkg, NEWBIE_SUB_GROUP)?;
    }
    let index = mission_refresh_index(pkg);
    for (group, SubGroup { ids, gated_head }) in &index.groups {
        if existing.is_empty() && group == NEWBIE_SUB_GROUP {
            continue;
        }
        if ids.iter().any(|id| existing.contains(id)) {
            if ids.iter().any(|id| !existing.contains(id))
                || state.get_i64(&["mission", "missionGroups", group]).is_none()
            {
                touched += ensure_group(state, pkg, group)?;
            }
            continue;
        }
        if gated_head.as_ref().is_some_and(|head| conditions_met(state, pkg, head)) {
            touched += ensure_group(state, pkg, group)?;
        }
    }
    Ok(touched)
}

/// 换期时整表替换档位，不能只清零已有键。官服档仅保留当期 `reward_daily_g_70` 的
/// 10 个档位和 `reward_weekly_g_4` 的 13 个档位。
fn reset_rewards_ladder(
    state: &mut PlayerState,
    pkg: &Package,
    is_weekly: bool,
    now: i64,
) -> Result<bool, RuleError> {
    let period = RewardPeriod::current(pkg, now, is_weekly);
    let mut changed = false;
    if state.get_i64(&period.balance()).unwrap_or(0) != 0 {
        state.set_i64(&period.balance(), 0)?;
        changed = true;
    }
    // 数据缺当期奖励组：不清档位表，避免把已领标记整表抹掉。
    if period.group.is_empty() {
        return Ok(changed);
    }
    let tiers = period_rewards_for_group(pkg, is_weekly, &period.group, now);
    if tiers.is_empty() {
        return Ok(changed);
    }
    let mut ladder = Map::new();
    for (_, def) in tiers {
        ladder.insert(def.id, json!(0));
    }
    let node = Value::Object(ladder);
    let path = ["mission", "missionRewards", "rewards", period.bucket];
    if state.get(&path).as_ref() != Some(&node) {
        state.set_value(&path, node)?;
        changed = true;
    }
    Ok(changed)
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
        "progress": [{ "target": target_of(meta), "value": 0 }],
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
    let mut groups = HashSet::new();
    for id in mission_ids {
        let Some(meta) = meta_of(pkg, id) else {
            continue;
        };
        if !meta.mission_group.is_empty() {
            groups.insert(meta.mission_group.clone());
        }
        rebuilt.insert(id.clone(), seed_node(&meta));
    }
    let rebuilt = Value::Object(rebuilt);
    let changed = state.get(&["mission", "missions", bucket]).as_ref() != Some(&rebuilt);
    state.set_value(&["mission", "missions", bucket], rebuilt)?;
    // 周期任务组可以再次完成，不能保留上个周期的组完成标记。
    for group in groups {
        if state.get_i64(&["mission", "missionGroups", &group]) != Some(0) {
            state.set_i64(&["mission", "missionGroups", &group], 0)?;
        }
    }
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
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        if meta.ty == WEEKLY_MISSION_TYPE {
            ids.push(id);
        }
    }
    reseed_group_bucket(state, pkg, WEEKLY_MISSION_TYPE, &ids)
}

/// 上一次周期刷新时间（官方字段 `status.lastRefreshTs`；0 = 从未刷新）。
fn last_refresh_ts(state: &mut PlayerState) -> i64 {
    state.get_i64(&LAST_REFRESH_PATH).unwrap_or(0)
}

pub fn mission_period_due(state: &mut PlayerState, now: i64) -> bool {
    refresh_due(last_refresh_ts(state), now)
}

fn refresh_due(last: i64, now: i64) -> bool {
    // 导入未来存档或业务时钟回拨时，保留刷新锚和未来周期的进度。
    last <= 0 || game_day_key(last) < game_day_key(now)
}

/// 业务操作前的周期刷新；不更新在线时间或战斗会话密钥。
/// 与同步入口共用重置逻辑，避免同一任务组跨日时仍能领取旧进度或兑换旧点数。
pub fn refresh_mission_period(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let last = last_refresh_ts(state);
    if !refresh_due(last, now) {
        return Ok(0);
    }
    let mut touched = act3d0_daily::reset(state, last, now)?;
    if crate::user_profile::reset_buy_ap_daily_limit(pkg, state)? {
        touched += 1;
    }
    touched += reseed_daily(state, pkg, now)?;
    if reset_rewards_ladder(state, pkg, false, now)? {
        touched += 1;
    }
    if last <= 0 || game_week_key(last) < game_week_key(now) {
        let owned_so = owned_special_operators(state, pkg);
        touched += reseed_weekly(state, pkg)?;
        touched += seed_special_operator_weekly(state, pkg, now, true, &owned_so)?;
        if reset_rewards_ladder(state, pkg, true, now)? {
            touched += 1;
        }
    }
    state.set_i64(&LAST_REFRESH_PATH, now)?;
    Ok(touched + 1)
}

/// 同步时除周期重置外，补齐已拥有特勤干员的任务，并维护现有新会话判定。
/// 官服存档 lastRefreshTs 可早于 lastOnlineTs=pushFlags.status；普通业务不能改后两者。
fn reset_periodic(
    state: &mut PlayerState, pkg: &Package, now: i64, owned_so: &HashSet<String>,
) -> Result<usize, RuleError> {
    let mut touched = refresh_mission_period(state, pkg, now)?;
    touched += seed_special_operator_weekly(state, pkg, now, false, owned_so)?;
    touched += seed_special_operator(state, pkg, owned_so)?;
    let last_online = state.get_i64(&LAST_ONLINE_PATH).unwrap_or(0);
    if last_online <= 0 || now.saturating_sub(last_online) >= SESSION_GAP_SECONDS {
        // 新会话：lastOnlineTs 与 pushFlags.status 同时推进到本次登录时刻（官服两值相等）。
        state.set_i64(&LAST_ONLINE_PATH, now)?;
        state.set_i64(&PUSH_FLAGS_STATUS_PATH, now)?;
        touched += 1;
    }
    Ok(touched)
}

fn repair_progress(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    let index = mission_refresh_index(pkg);
    for bucket in buckets {
        for (mission_id, meta) in index.candidates(state, &bucket, None) {
            let path = ["mission", "missions", &meta.ty, &meta.id, "progress"];
            // array_len 也统计对象成员，异常对象仍须走已领取任务的补缺逻辑。
            if state.array_len(&path) == Some(1) && state.object_len(&path).is_none() {
                continue;
            }
            let node_state = state_of(state, &bucket, &mission_id);
            let mut progress = progress_entries(state, &meta.ty, &meta.id);
            let Some(first) = progress.next() else {
                if node_state == MISSION_STATE_CLAIMED {
                    set_node(state, &meta, MISSION_STATE_CLAIMED, 1, 1)?;
                    touched += 1;
                }
                continue;
            };
            // 历史存档里有的任务把同一条 progress 复制了多份（官方是单条）。
            if progress.len() > 0 && progress.all(|entry| entry == first) {
                write_node(state, &meta, node_state.max(1), first.0, first.1)?;
                touched += 1;
            }
        }
    }
    Ok(touched)
}

pub(crate) struct CheckedMissions {
    index: Weak<MissionRefreshIndex>,
    missions: ObjectStamp,
    groups: ObjectStamp,
    stages: ObjectStamp,
    active: Vec<Arc<MissionDef>>,
}

impl CheckedMissions {
    fn capture(state: &mut PlayerState, index: &Arc<MissionRefreshIndex>) -> Option<Self> {
        // MAIN 为空时，根组是否播种还取决于本次业务时间。
        if state.object_len(&["mission", "missions", "MAIN"])? == 0 {
            return None;
        }
        Some(Self {
            index: Arc::downgrade(index),
            missions: state.object_stamp(&["mission", "missions"])?,
            groups: state.object_stamp(&["mission", "missionGroups"])?,
            stages: state.object_stamp(&["dungeon", "stages"])?,
            active: Vec::new(),
        })
    }

    fn matches(&self, state: &mut PlayerState, index: &Arc<MissionRefreshIndex>) -> bool {
        self.index.as_ptr() == Arc::as_ptr(index)
            && state.object_stamp(&["mission", "missions"]).is_some_and(|s| self.missions.matches(&s))
            && state.object_stamp(&["mission", "missionGroups"]).is_some_and(|s| self.groups.matches(&s))
            && state.object_stamp(&["dungeon", "stages"]).is_some_and(|s| self.stages.matches(&s))
    }
}

fn refresh_active(
    state: &mut PlayerState, pkg: &Package, index: &MissionRefreshIndex, mut checked: Option<&mut CheckedMissions>,
) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if mainss::permanent_activity(pkg, &meta).is_some()
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
            if let Some(check) = checked.as_deref_mut() {
                check.active.push(meta);
            }
        }
    }
    Ok(touched)
}

/// 真正没有 MAIN 进度/完成组历史的新号，只播种表里唯一的 MAIN 根组。
/// 不硬编码任务 id；数据有多个根或根时间窗不生效时保守不播种。
fn seed_initial_main(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    if state.object_len(&["mission", "missions", "MAIN"]).unwrap_or(0) > 0 {
        return Ok(0);
    }
    let index = group_refresh_index(pkg);
    let [(id, group)] = index.main_roots.as_slice() else {
        return Ok(0);
    };
    if index.main_ids.iter().any(|id| state.get_i64(&["mission", "missionGroups", id]) == Some(1)) {
        return Ok(0);
    }
    if (group.start_ts > 0 && now < group.start_ts)
        || (group.end_ts > 0 && now > group.end_ts)
        || group.mission_ids.is_empty()
        || group.mission_ids.iter().any(|mission_id| {
            meta_of(pkg, mission_id)
                .map(|meta| meta.ty != "MAIN" || meta.mission_group != *id)
                .unwrap_or(true)
        })
    {
        return Ok(0);
    }
    let mut touched = 0;
    for mission_id in &group.mission_ids {
        let Some(meta) = meta_of(pkg, mission_id) else {
            continue;
        };
        let holding = if conditions_met(state, pkg, &meta) {
            MISSION_STATE_ACTIVE
        } else {
            MISSION_STATE_LOCKED
        };
        if set_node(state, &meta, holding, target_of(&meta), 0)? {
            touched += 1;
        }
        if holding == MISSION_STATE_ACTIVE {
            refresh_mission(state, pkg, &meta)?;
        }
    }
    ensure_group_marker(state, id)?;
    Ok(touched)
}

/// 登录/同步时刷新：重置、修复、SUB 解锁、进行中任务回算。
pub fn refresh_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let owned = owned_special_operators(state, pkg);
    refresh_with_operators(state, pkg, now, &owned, &mut None)
}

pub(crate) fn refresh_with_operators(
    state: &mut PlayerState, pkg: &Package, now: i64, owned: &HashSet<String>,
    checked: &mut Option<Arc<CheckedMissions>>,
) -> Result<usize, RuleError> {
    let mut touched = reset_periodic(state, pkg, now, owned)?;
    let index = mission_refresh_index(pkg);
    if let Some(last) = checked.as_ref().filter(|last| last.matches(state, &index)) {
        // 仅复用任务选择和顺序。进度还会读取干员、基建、等级等实时状态。
        for meta in &last.active {
            touched += usize::from(refresh_mission(state, pkg, meta)?);
        }
    } else {
        let before = touched;
        let mut next = CheckedMissions::capture(state, &index);
        touched += repair_progress(state, pkg)?;
        touched += repair_completed_groups(state, pkg)?;
        touched += seed_initial_main(state, pkg, now)?;
        touched += sync_sub_missions(state, pkg)?;
        touched += unlock_ready_missions(state, pkg)?;
        // 补组标记可能写入但不增加 touched，必须同时核对对象标记。
        next = next.filter(|check| touched == before && check.matches(state, &index));
        touched += refresh_active(state, pkg, &index, next.as_mut())?;
        *checked = next.filter(|check| check.matches(state, &index)).map(Arc::new);
    }
    touched += guide_v3::refresh(state, pkg, now)?;
    Ok(touched)
}

pub(crate) fn on_newcomer_unlock(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if stage_id == crate::open_server::v3::UNLOCK_STAGE {
        crate::open_server::v3::refresh_daily(state, pkg, now)?;
        guide_v3::refresh(state, pkg, now)?;
    }
    Ok(())
}

/// 主线任务没有显式 PreMissionIds，按官方编号推进下一条。
/// SUB / DAILY / WEEKLY 的图依赖由 unlock_ready_missions 处理，不能用后缀近似。
fn next_mission_id(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> Option<String> {
    let current = meta_of(pkg, mission_id)?;
    if current.ty != "MAIN" {
        return None;
    }
    let (prefix, tail) = mission_id.rsplit_once('_')?;
    let number = tail.parse::<i64>().ok()?;
    let candidate = format!("{prefix}_{}", number.checked_add(1)?);
    let meta = meta_of(pkg, &candidate)?;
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

/// 按显式任务图与关卡门槛解锁所有已播种的后继（支持分叉和多个前置）。
///
/// `sub_86` 同时解锁 `sub_87..93`，`sub_7` 解锁 `sub_9` 而非 `sub_8`。
/// 后缀只用于主线的隐式顺序；激活时保留既有进度，再从存档回算。
fn unlock_ready_missions(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let mut touched = 0;
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let index = mission_refresh_index(pkg);
    for bucket in buckets {
        for (id, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_LOCKED)) {
            // 旧日常别名可能已在本轮激活同一规范键。
            if bucket == "DAILY" && state_of(state, &bucket, &id) != MISSION_STATE_LOCKED {
                continue;
            }
            if meta.ty != bucket
                || mainss::permanent_activity(pkg, &meta).is_some()
                || (meta.pre_mission_ids.is_empty()
                    && meta.unlock_condition.is_empty()
                    && meta.ty != "SUB"
                    && group_dependency(pkg, &meta.mission_group).is_none())
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let (target, value) = first_progress(state, &meta)
                .unwrap_or_else(|| (target_of(&meta), 0));
            let value = periodic_predecessor(&meta, &index.definitions)
                .map_or(value, |prior| value.max(saved_value(state, prior)));
            if write_node(state, &meta, MISSION_STATE_ACTIVE, target.max(1), value)? {
                touched += 1;
            }
            if refresh_mission(state, pkg, &meta)? {
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 进度按「单场最大值」而不是累加的模板。
fn max_only_template(template: &str) -> bool {
    matches!(template, "StageWithEnemyKill" | "BattleWithEnemyKill")
}

fn activity_mission_list(pkg: &Package) -> Option<dtnext_data::List<'_>> {
    pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?.list(ACTIVITY_MISSION_FIELD)
}

fn activity_mission_rows(pkg: &Package) -> impl Iterator<Item = Record<'_>> {
    activity_mission_list(pkg).into_iter().flat_map(dtnext_data::List::records)
}

fn group_mission_rows<'a>(
    pkg: &'a Package,
    group_id: &'a str,
) -> impl Iterator<Item = Record<'a>> + 'a {
    activity_mission_rows(pkg).filter(move |row| row.str("MissionGroup") == Some(group_id))
}

/// 活动任务桶名使用 ACTIVITY，进度刷新时跳过奖励解析。
fn activity_definition(pkg: &Package, row: &Record<'_>, with_rewards: bool) -> Option<MissionDef> {
    let mut meta = meta_from_record(pkg, row.str("Id")?, row, Some(ACTIVITY_MISSION_TYPE));
    if with_rewards {
        meta.rewards = rewards_of(pkg, row);
    }
    Some(meta)
}

fn activity_definitions<'a>(
    pkg: &'a Package,
    group_id: &'a str,
    with_rewards: bool,
) -> impl Iterator<Item = MissionDef> + 'a {
    group_mission_rows(pkg, group_id)
        .filter_map(move |row| activity_definition(pkg, &row, with_rewards))
}

fn activity_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let row = activity_mission_rows(pkg).find(|row| row.str("Id") == Some(mission_id))?;
    activity_definition(pkg, &row, true)
}

pub(crate) fn activity_missions_for_group(pkg: &Package, group_id: &str) -> Vec<MissionDef> {
    activity_definitions(pkg, group_id, true).collect()
}

pub(crate) fn activity_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
    let root = pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let groups = root.list("MissionGroup")?;
    for index in 0..groups.len() {
        let Some(group) = groups.table(index) else {
            continue;
        };
        if group.str("Id") != Some(group_id) {
            continue;
        }
        return Some(GroupDef {
            ty: ACTIVITY_MISSION_TYPE.to_string(),
            pre_mission_group: group.str("PreMissionGroup").unwrap_or("").to_string(),
            mission_ids: str_list(&group, "MissionIds"),
            rewards: rewards_of(pkg, &group),
            start_ts: group.i64("StartTs").unwrap_or(-1),
            end_ts: group.i64("EndTs").unwrap_or(-1),
        });
    }
    None
}

pub(crate) fn activity_missions(
    pkg: &Package,
    group_id: &str,
) -> Option<(GroupDef, Vec<MissionDef>)> {
    let group = activity_group(pkg, group_id)?;
    let missions = activity_mission_list(pkg)?
        .records()
        .filter(|row| row.str("MissionGroup") == Some(group_id))
        .filter(|row| {
            row.str("Id").is_some_and(|id| group.mission_ids.iter().any(|member| member == id))
        })
        .filter_map(|row| activity_definition(pkg, &row, true))
        .collect();
    Some((group, missions))
}

/// 更新自动领奖任务，返回本次是否首次达到领奖条件。
pub(crate) fn advance_auto_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    meta: &MissionDef,
    target: i64,
    delta: i64,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !group_unlocked(state, group)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let value = saved.max(0).saturating_add(delta);
    let complete = delta > 0 && value >= target;
    let node_state = if complete {
        MISSION_STATE_CLAIMED
    } else {
        MISSION_STATE_ACTIVE
    };
    write_node(state, meta, node_state, target, value)?;
    Ok(complete)
}

pub(crate) fn complete_rewardless_activity_group(
    state: &mut PlayerState,
    group_id: &str,
    group: &GroupDef,
) -> Result<(), RuleError> {
    if group.rewards.is_empty()
        && !group.mission_ids.is_empty()
        && group
            .mission_ids
            .iter()
            .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    }
    Ok(())
}

pub(crate) fn refresh_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    update_act13d5_missions(state, pkg, now, None)
}

fn update_act13d5_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: Option<&BattleMissionCtx>,
) -> Result<usize, RuleError> {
    let Some(edition) = crate::act13d5::edition_at(pkg, now, battle.is_none()) else {
        return Ok(0);
    };
    if !crate::act13d5::unlocked(state) {
        return Ok(0);
    }
    let Some(group) = activity_group(pkg, edition) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for row in group_mission_rows(pkg, edition) {
        let Some(id) = row.str("Id") else {
            continue;
        };
        if group.mission_ids.iter().any(|mission_id| mission_id == id) {
            let meta = meta_from_record(pkg, id, &row, Some(ACTIVITY_MISSION_TYPE));
            touched += usize::from(update_act13d5_mission(state, pkg, &meta, battle)?);
        }
    }
    Ok(touched)
}

fn update_act13d5_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&BattleMissionCtx>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = saved_value(state, meta);
    let stages = param_at(meta, 1);
    let battle = battle.filter(|ctx| stages.split('^').any(|id| id == ctx.stage_id));
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        // 复刻继承关卡存档，场外活动专区从本期战报累计。
        ("CompleteStageAct", "1") => {
            let required = int_or(param_at(meta, 3), 2);
            let cleared = battle.is_some_and(|ctx| ctx.complete_state >= required);
            saved.saturating_add(i64::from(cleared))
        }
        ("EnemyKill", "0") => saved.saturating_add(battle.map_or(0, |ctx| ctx.kills)),
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
}

fn activity_reward_window_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> bool {
    if !group.mission_ids.iter().any(|id| id == &meta.id) || !group_unlocked(state, group) {
        return false;
    }
    if meta.mission_group == crate::default_activity::ID {
        return crate::default_activity::rewarding(pkg, now)
            && crate::default_activity::entered(state);
    }
    if crate::act13d5::is_edition(&meta.mission_group) {
        return crate::act13d5::unlocked(state)
            && crate::act13d5::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if act19side::is_edition(&meta.mission_group) {
        return crate::act19side::entered(state)
            && crate::act19side::edition_at(pkg, now, true) == Some(meta.mission_group.as_str());
    }
    if crate::act9d0::is_activity(pkg, &meta.mission_group)
        && !crate::act9d0::custom_edition(&meta.mission_group)
    {
        return crate::act9d0::rewarding(pkg, &meta.mission_group, now)
            && crate::act9d0::entered(state, pkg, &meta.mission_group);
    }
    // 参考实现 activityId 精确匹配 MissionGroup.Id；不按 id 前缀猜测活动归属。
    let Some(activity) = pkg.record(ACTIVITY_TABLE, "BasicInfo", &meta.mission_group) else {
        return false;
    };
    let Some(start) = activity.i64("StartTime") else {
        return false;
    };
    let Some(reward_end) = activity.i64("RewardEndTime") else {
        return false;
    };
    // 活动玩法 EndTime 之后仍可能领奖；只以官方奖励截止时间裁决。
    start >= 0 && reward_end >= start && now >= start && now <= reward_end
}
