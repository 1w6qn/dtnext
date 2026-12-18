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

use dtnext_rules_core::reward::{merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER, PROFESSION_ENUM,
};

mod battle;
mod claims;
mod evaluation;
mod events;
mod faction;
mod special_operator;

use dtnext_rules_core::mission::{
    GroupDef, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED, MissionDef,
    PeriodRewardDef, add_progress, add_progress_branch, daily_mission_group, is_unlocked,
    load_group,
    begin_period_reset, conditions_met, first_progress, group_dependency, group_unlocked, int_or,
    meta_from_record, meta_of, mission_refresh_index, param_at,
    period_rewards_for_group, periodic_predecessor, progress_entries, progress_full,
    saved_value, set_node, state_of, state_path, target_of, write_node,
    MissionRefreshIndex, MissionTarget, RewardPeriod, SubGroup, ACTIVITY_MISSION_TYPE,
    LAST_REFRESH_PATH, MISSION_TABLE, SPECIAL_OPERATOR_MISSION_TYPE, WEEKLY_MISSION_TYPE,
};
pub use battle::{BattleMissionCtx, on_cost_ap};
pub(crate) use battle::{advance_battle, advance_stage, battle_stat_count};
pub(crate) use claims::{can_confirm, confirm_group, confirm_standard, exchange_rewards};
use evaluation::diy_comfort_value;
pub(crate) use evaluation::evaluate_value;
pub use events::{on_set_assist_char_list, on_char_upgrade, on_diy_comfort, on_evolve_char};
pub(crate) use events::refresh_growth_counts;
use faction::completed_power_count;
pub(crate) use faction::power_ids_of;
pub use faction::on_gain_team_char;
use special_operator::{
    active_special_operator_weekly_ids, seed_special_operator, seed_special_operator_weekly,
    special_operator_board_unlocked,
};
pub(crate) use special_operator::{
    on_rlv2_settled, owned_special_operators, special_operator_mission, special_training_completed,
    sync_special_training, sync_special_weekly,
};

/// 由上层指定独立维护进度的任务，以及奖励入账时要联动的业务。
pub(crate) struct MissionRules {
    pub external_progress: fn(&Package, &MissionDef) -> bool,
    pub grant: fn(
        &mut PlayerState, &Package, i64, &[RewardBundle], &mut MissionOutcome, &str, bool,
    ) -> Result<(), RuleError>,
}

/// 新手任务组（SUB 桶为空时初始化）。
const NEWBIE_SUB_GROUP: &str = "sub_g_1";
/// 特勤干员周任务桶名（独立于 MissionGroups 周期组，来自 SoCharMissionGroupInfo）。
pub(super) const SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE: &str = "SPECIAL_OPERATOR_WEEKLY";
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

pub(crate) fn ensure_group_marker(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let path = ["mission", "missionGroups", id];
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    Ok(())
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

// —— 任务组（SUB 新手任务链）——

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

/// 业务操作前的周期刷新；不更新在线时间或战斗会话密钥。
/// 与同步入口共用重置逻辑，避免同一任务组跨日时仍能领取旧进度或兑换旧点数。
pub fn refresh_mission_period(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let Some(reset) = begin_period_reset(state, now)? else {
        return Ok(0);
    };
    let mut touched = reset.changed;
    // 购买理智也使用 lastRefreshTs，推进共享刷新锚前必须先重置旧内容包的额度。
    if let Some(limit) = dtnext_rules_core::item::buy_ap_daily_limit(pkg) {
        touched += usize::from(state.set_i64(&["status", "buyApRemainTimes"], limit)?);
    }
    touched += reseed_daily(state, pkg, now)?;
    if reset_rewards_ladder(state, pkg, false, now)? {
        touched += 1;
    }
    if reset.weekly {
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
    state: &mut PlayerState,
    pkg: &Package,
    index: &MissionRefreshIndex,
    mut checked: Option<&mut CheckedMissions>,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
    let Some(buckets) = state.object_keys(&["mission", "missions"]) else {
        return Ok(0);
    };
    let mut touched = 0;
    for bucket in buckets {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if (rules.external_progress)(pkg, &meta)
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

pub(crate) fn refresh_progress(
    state: &mut PlayerState, pkg: &Package, now: i64, owned: &HashSet<String>,
    checked: &mut Option<Arc<CheckedMissions>>,
    rules: &MissionRules,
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
        touched += unlock_ready_missions(state, pkg, rules)?;
        // 补组标记可能写入但不增加 touched，必须同时核对对象标记。
        next = next.filter(|check| touched == before && check.matches(state, &index));
        touched += refresh_active(state, pkg, &index, next.as_mut(), rules)?;
        *checked = next.filter(|check| check.matches(state, &index)).map(Arc::new);
    }
    Ok(touched)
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
fn unlock_ready_missions(
    state: &mut PlayerState,
    pkg: &Package,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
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
                || (rules.external_progress)(pkg, &meta)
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
