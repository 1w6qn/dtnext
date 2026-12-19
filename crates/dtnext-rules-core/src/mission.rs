//! 任务定义、解锁条件、阶段目标与事件推进。领奖和关联业务由上层规则处理。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
use crate::reset::{game_day_key, game_week_key, weekday_from_game_day};
use crate::reward::{GrantedItem, RewardBundle, ITEM_TYPE_ENUM};
use crate::{str_list, RuleError};

pub mod act3d0_daily;
pub mod collection;
mod definitions;
mod events;
mod execution;
pub mod mission_only;

pub use definitions::*;
pub use events::*;
pub use execution::{claim_status, claimable_progress, tracking, ClaimGate, MissionExecutor, MissionStatus, MissionTemplate, ProgressUpdate};

pub enum ActivityClaim<'a> {
    Single(&'a str),
    List(&'a [String]),
    Group(&'a str),
}

#[derive(Debug, Clone, Default)]
pub struct MissionOutcome {
    pub items: Vec<GrantedItem>,
    /// TemplateActivityConfirmMissionResponse.items（RewardItemModel），逐次保留 CHAR 的真实结果。
    pub reward_items: Vec<Value>,
    /// ConfirmMissionGroupResponse.items（MissionGroupRewards），保留实际干员获取结果。
    pub group_rewards: Vec<Value>,
    pub changed: bool,
}

pub const SPECIAL_OPERATOR_MISSION_TYPE: &str = "SPECIAL_OPERATOR";
pub const MISSION_TABLE: &str = "mission_table";
pub use crate::tables::{ACTIVITY_TABLE, ACTIVITY_CLASS};
const ACTIVITY_MISSION_FIELD: &str = "MissionData";
pub const ACTIVITY_MISSION_TYPE: &str = "ACTIVITY";
const MISSION_TYPE_ENUM: &str = "enum__Torappu_MissionType";

pub const MISSION_STATE_LOCKED: i64 = 1;
pub const MISSION_STATE_ACTIVE: i64 = 2;
pub const MISSION_STATE_CLAIMED: i64 = 3;

pub const WEEKLY_MISSION_TYPE: &str = "WEEKLY";

pub const LAST_REFRESH_PATH: [&str; 2] = ["status", "lastRefreshTs"];

pub fn state_path<'a>(bucket: &'a str, mission_id: &'a str) -> [&'a str; 4] {
    ["mission", "missions", bucket, mission_id]
}

pub fn state_of(state: &mut PlayerState, bucket: &str, mission_id: &str) -> i64 {
    let path = state_path(bucket, mission_id);
    state
        .get_i64(&[path[0], path[1], path[2], path[3], "state"])
        .unwrap_or(0)
}

pub fn stage_state(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

pub fn stage_complete_times(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0)
}

/// 独立累计值优先于关卡存档。演习、突袭等无法区分场次的目标保留原进度。
pub fn counter_or_stage_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    if let Some(value) = act3d0_daily::cumulative(state, meta) {
        return Some(value);
    }
    let stages = meta.param.get(1)?;
    match meta.template.as_str() {
        "CompleteMainStage" => {
            let target = int_or(param_at(meta, 2), 1).max(1);
            Some(stage_complete_times(state, stages).min(target))
        }
        "CompleteStage" if param_at(meta, 0) == "0" => {
            let target = int_or(param_at(meta, 2), 1).max(1);
            let mut times = 0;
            for stage in stages.split('^') {
                if stage_state(state, stage) >= 2 {
                    times += stage_complete_times(state, stage);
                }
            }
            Some(times.min(target))
        }
        "CompleteAnyStage" => {
            let required = int_or(meta.param.get(2)?, 2).min(3);
            Some(i64::from(stages.split('^').any(|id| stage_state(state, id) >= required)))
        }
        _ => None,
    }
}

pub fn int_or(text: &str, default: i64) -> i64 {
    text.parse::<i64>().unwrap_or(default)
}

pub fn is_unlocked(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> bool {
    let Some(meta) = meta_of(pkg, mission_id) else {
        return false;
    };
    conditions_met(state, pkg, &meta)
}

// 旧日常组没有前置。解锁判定不需要展开整组的成员和奖励。
pub fn group_dependency<'a>(pkg: &'a Package, group: &str) -> Option<&'a str> {
    pkg.record(MISSION_TABLE, "MissionGroups", group)?
        .str("PreMissionGroup")
        .filter(|id| !id.is_empty())
}

pub fn conditions_met(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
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

pub fn group_unlocked(state: &mut PlayerState, group: &GroupDef) -> bool {
    group.pre_mission_group.is_empty()
        || state.get_i64(&["mission", "missionGroups", &group.pre_mission_group]) == Some(1)
}

pub fn progress_entries(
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

pub fn first_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<(i64, i64)> {
    progress_entries(state, &meta.ty, &meta.id).next()
}

pub fn saved_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    first_progress(state, meta).map_or(0, |(_, value)| value)
}

pub fn progress_full(state: &mut PlayerState, meta: &MissionDef) -> bool {
    let mut progress = progress_entries(state, &meta.ty, &meta.id);
    progress.len() > 0
        && progress.all(|(target, value)| MissionTarget::new(meta, target).reached(value))
}

pub struct MissionTarget {
    display: i64,
    team_requirement: Option<i64>,
}

impl MissionTarget {
    pub fn new(meta: &MissionDef, display: i64) -> Self {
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

    pub fn required(&self) -> i64 {
        self.team_requirement.unwrap_or(self.display)
    }

    pub fn reached(&self, value: i64) -> bool {
        let required = self.required();
        required > 0 && value >= required
    }
}

/// 写任务节点：state + 单条 progress（官方结构；历史存档里被复制成 29 条的脏数据也归一）。
pub fn set_node(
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

pub fn write_node(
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

pub fn mission_node(node_state: i64, target: i64, value: i64) -> Value {
    json!({
        "state": node_state,
        "progress": [{ "target": target, "value": value }],
    })
}

/// 只识别完整的单目标 0/1 节点。额外字段和旧格式仍走原值比较与修复。
pub fn binary_progress(row: &dtnext_state::ObjectRow<'_>, phase: i64) -> Option<i64> {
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

pub fn write_mission_node(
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

pub fn add_progress(
    state: &mut PlayerState,
    pkg: &Package,
    template: MissionTemplate,
    delta: i64,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    MissionExecutor::new(state, pkg).apply(template, |_, _| Some(ProgressUpdate::Increment(delta)))
}

fn add_progress_where(
    state: &mut PlayerState,
    pkg: &Package,
    template: MissionTemplate,
    delta: i64,
    accept: &dyn Fn(&MissionDef) -> bool,
) -> Result<usize, RuleError> {
    if delta <= 0 {
        return Ok(0);
    }
    // 旧日常共享独立计数；招募需要区分开始与完成，由完成事件单独通知。
    let mut touched = 0;
    if template != MissionTemplate::NormalGacha {
        let now = last_refresh_ts(state);
        touched += act3d0_daily::advance(state, pkg, now, template.as_str(), delta, accept)?;
    }
    touched += MissionExecutor::new(state, pkg).apply(template, |_, meta| {
        accept(meta).then_some(ProgressUpdate::Increment(delta))
    })?;
    Ok(touched)
}

fn suffix_of(mission_id: &str) -> i64 {
    mission_id
        .rsplit_once('_')
        .and_then(|(_, tail)| tail.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

/// 独立日常链按模板共享一份累计值，不再逐节点累计同一事件。
pub fn uses_independent_counter(meta: &MissionDef) -> bool {
    meta.mission_group == act3d0_daily::GROUP
}

// 周期任务的前置控制领取顺序，不是下一档的计数起点。只串联同组同条件、
// 唯一前置且阈值递增的累计任务；独立活动与按场取最大值的模板不参与。
fn periodic_counter_slot(meta: &MissionDef) -> Option<usize> {
    if !matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE)
        || meta.mission_group.is_empty()
        || uses_independent_counter(meta)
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

pub fn periodic_predecessor<'a>(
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

/// 只缓存内容定义。事件按模板定位，登录按玩家存档选取，周期刷新按组重建。
pub struct MissionIndex {
    pub definitions: HashMap<String, Arc<MissionDef>>,
    by_template: HashMap<MissionTemplate, Vec<Arc<MissionDef>>>,
    pub weekly: Vec<Arc<MissionDef>>,
    weekly_by_group: HashMap<String, Vec<Arc<MissionDef>>>,
    unlockable: HashMap<String, std::collections::BTreeMap<Arc<str>, Arc<MissionDef>>>,
    periodic_limits: HashMap<String, i64>,
    pub groups: std::collections::BTreeMap<String, SubGroup>,
}

#[derive(Default)]
pub struct SubGroup {
    pub ids: Vec<String>,
    pub gated_head: Option<Arc<MissionDef>>,
}

pub fn mission_index(pkg: &Package) -> Arc<MissionIndex> {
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
        let mut by_template = HashMap::<MissionTemplate, Vec<Arc<MissionDef>>>::new();
        let mut weekly = Vec::new();
        let mut weekly_by_group = HashMap::<String, Vec<Arc<MissionDef>>>::new();
        let mut unlockable = HashMap::<String, std::collections::BTreeMap<Arc<str>, Arc<MissionDef>>>::new();
        let mut ordered: Vec<_> = definitions.values().collect();
        ordered.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        for meta in ordered {
            if meta.ty == WEEKLY_MISSION_TYPE {
                weekly.push(Arc::clone(meta));
                weekly_by_group.entry(meta.mission_group.clone()).or_default().push(Arc::clone(meta));
            }
            // 任务前置、关卡及组前置在这里选出候选；玩家条件仍在执行时核对。
            if !meta.pre_mission_ids.is_empty()
                || !meta.unlock_condition.is_empty()
                || meta.ty == "SUB"
                || group_dependency(pkg, &meta.mission_group).is_some()
            {
                unlockable.entry(meta.ty.clone()).or_default().insert(Arc::from(meta.id.as_str()), Arc::clone(meta));
            }
            if !uses_independent_counter(meta) {
                if let Some(template) = MissionTemplate::parse(&meta.template) {
                    by_template.entry(template).or_default().push(Arc::clone(meta));
                }
            }
        }
        MissionIndex { definitions, groups, by_template, weekly, weekly_by_group, unlockable, periodic_limits }
    })
}

impl MissionIndex {
    pub fn definition(&self, id: &str) -> Option<Arc<MissionDef>> {
        self.definitions.get(id).cloned().or_else(|| act3d0_daily::mission(id).map(Arc::new))
    }

    pub fn weekly_in_group(&self, group: &str) -> &[Arc<MissionDef>] {
        self.weekly_by_group.get(group).map(Vec::as_slice).unwrap_or_default()
    }

    /// 有门槛的任务预先按存档桶建立索引；历史日常仍按真实存档键解析。
    pub fn unlock_candidates(
        &self,
        state: &mut PlayerState,
        pkg: &Package,
        bucket: &str,
    ) -> Vec<(Arc<str>, Arc<MissionDef>)> {
        let path = ["mission", "missions", bucket];
        let indexed = self.unlockable.get(bucket);
        if bucket != "DAILY" {
            let Some(indexed) = indexed else { return Vec::new() };
            if indexed.len() < state.object_len(&path).unwrap_or(0) {
                return indexed.iter().filter(|(id, _)| {
                    state.object_row(&state_path(bucket, id))
                        .and_then(|row| row.get_i64("state")) == Some(MISSION_STATE_LOCKED)
                }).map(|(id, meta)| (Arc::clone(id), Arc::clone(meta))).collect();
            }
        }
        let mut out = Vec::new();
        if let Some(rows) = state.object_rows(&path) {
            for (id, row) in rows {
                if row.get_i64("state") != Some(MISSION_STATE_LOCKED) {
                    continue;
                }
                let meta = indexed.and_then(|by_id| by_id.get(id)).cloned().or_else(|| {
                    if bucket != "DAILY" || self.definitions.contains_key(id.as_ref()) {
                        return None;
                    }
                    act3d0_daily::mission(id)
                        .filter(|meta| !meta.pre_mission_ids.is_empty()
                            || !meta.unlock_condition.is_empty()
                            || group_dependency(pkg, &meta.mission_group).is_some())
                        .map(Arc::new)
                });
                if let Some(meta) = meta {
                    out.push((Arc::clone(id), meta));
                }
            }
        }
        out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn candidates(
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
                if let Some(meta) = self.definition(id) {
                    tasks.push((Arc::clone(id), meta));
                }
            }
        }
        tasks.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        tasks
    }
}

/// 上一次周期刷新时间（官方字段 `status.lastRefreshTs`；0 = 从未刷新）。
pub fn last_refresh_ts(state: &mut PlayerState) -> i64 {
    state.get_i64(&LAST_REFRESH_PATH).unwrap_or(0)
}

pub fn mission_period_due(state: &mut PlayerState, now: i64) -> bool {
    refresh_due(last_refresh_ts(state), now)
}

fn refresh_due(last: i64, now: i64) -> bool {
    // 导入未来存档或业务时钟回拨时，保留刷新锚和未来周期的进度。
    last <= 0 || game_day_key(last) < game_day_key(now)
}

pub struct PeriodReset {
    pub changed: usize,
    pub weekly: bool,
}

/// 换日先清理独立计数和已结束的限定日常。上层完成任务播种与兑换档位重建后才更新刷新锚。
pub fn begin_period_reset(state: &mut PlayerState, now: i64) -> Result<Option<PeriodReset>, RuleError> {
    let last = last_refresh_ts(state);
    if !refresh_due(last, now) {
        return Ok(None);
    }
    Ok(Some(PeriodReset {
        changed: act3d0_daily::reset(state, last, now)?,
        weekly: last <= 0 || game_week_key(last) < game_week_key(now),
    }))
}

fn activity_mission_list(pkg: &Package) -> Option<dtnext_data::List<'_>> {
    pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?.list(ACTIVITY_MISSION_FIELD)
}

fn activity_mission_rows(pkg: &Package) -> impl Iterator<Item = Record<'_>> {
    activity_mission_list(pkg).into_iter().flat_map(dtnext_data::List::records)
}

pub fn group_mission_rows<'a>(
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

pub fn activity_definitions<'a>(
    pkg: &'a Package,
    group_id: &'a str,
    with_rewards: bool,
) -> impl Iterator<Item = MissionDef> + 'a {
    group_mission_rows(pkg, group_id)
        .filter_map(move |row| activity_definition(pkg, &row, with_rewards))
}

pub fn activity_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let row = activity_mission_rows(pkg).find(|row| row.str("Id") == Some(mission_id))?;
    activity_definition(pkg, &row, true)
}

pub fn activity_missions_for_group(pkg: &Package, group_id: &str) -> Vec<MissionDef> {
    activity_definitions(pkg, group_id, true).collect()
}

pub fn activity_group(pkg: &Package, group_id: &str) -> Option<GroupDef> {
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

pub fn activity_missions(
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

/// 战斗任务结算所需的 battleStart 凭证与战报数据。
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

pub fn battle_stat_count(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
        .max(0)
}

pub fn activity_battle_event_count(extra: &Value, enemies: &Value, unit: &str, event: &str) -> i64 {
    if let Some(value) = extra.get(format!("SIMPLE,{unit},{event}")) {
        return battle_stat_count(value);
    }
    if event != "killed" {
        return 0;
    }
    // 战报缺少自定义击杀事件时，按同一敌人的有效死亡数回算。
    enemies
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let key = entry.get("Key")?;
            if key["enemyId"].as_str() != Some(unit)
                || !matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
                || key["isInvalidKilled"].as_bool() == Some(true)
                || battle_stat_count(&key["isInvalidKilled"]) != 0
            {
                return None;
            }
            Some(battle_stat_count(&entry["Value"]))
        })
        .fold(0, i64::saturating_add)
}

pub fn ensure_group_marker(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let path = ["mission", "missionGroups", id];
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    Ok(())
}

/// 更新自动领奖任务，返回本次是否首次达到领奖条件。
pub fn advance_auto_activity_mission(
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

pub fn complete_rewardless_activity_group(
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

#[cfg(test)]
mod complete_main_stage_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed e79 resource package"]
    fn e79_main_43_without_count_uses_one_normal_clear() {
        let pkg = Package::open_tables(std::env::var_os("DTNEXT_MISSION_TEST_PACKAGE").unwrap(), &[MISSION_TABLE]).unwrap();
        let mut meta = meta_of(&pkg, "main_43").unwrap();
        assert_eq!(meta.param, ["1", "main_05-03"]);
        let fixture = |times| PlayerState::from_save_str(&json!({
            "dungeon": {"stages": {
                "main_05-03": {"state": 3, "completeTimes": times},
                "main_05-03#f#": {"state": 3, "completeTimes": 6}
            }}
        }).to_string()).unwrap();
        assert_eq!(counter_or_stage_progress(&mut fixture(0), &meta), Some(0));
        assert_eq!(counter_or_stage_progress(&mut fixture(1), &meta), Some(1));
        meta.param.push("4".into());
        assert_eq!(counter_or_stage_progress(&mut fixture(3), &meta), Some(3));
    }
}