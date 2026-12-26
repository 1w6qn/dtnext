pub use dtnext_data::tables::MISSION_TABLE;
use crate::activity::{stage_cleared, window::ActivityWindow};
use crate::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
use crate::prelude::*;
use crate::reset::{game_day_key, game_week_key, weekday_from_game_day};
use crate::reward::{GrantedItem, RewardBundle, ITEM_TYPE_ENUM};
use crate::str_list;
use std::collections::HashMap;
use std::sync::Arc;

pub mod act3d0_daily {
    use super::{
        daily_mission_group, game_day_key, last_refresh_ts, load_group, meta_of, saved_value,
        state_of, target_of, write_node, GroupDef, MissionDef, MISSION_STATE_ACTIVE,
    };
    use crate::ext::{ext_get_i64, ext_remove, ext_set_i64};
    use crate::prelude::*;

    pub const GROUP: &str = "daily_g_3";
    const DAILY: &str = "DAILY";
    const COUNTERS: &[&str] = &["mission", "act3d0Daily"];

    pub fn reset(state: &mut PlayerState) -> RuleResult<usize> {
        Ok(usize::from(ext_remove(state, COUNTERS)?))
    }

    fn counter_path(template: &str) -> [&str; 3] {
        [COUNTERS[0], COUNTERS[1], template]
    }

    pub fn cumulative(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
        if meta.mission_group != GROUP {
            return None;
        }
        ext_get_i64(state, &counter_path(&meta.template)).map(|value| value.min(target_of(meta)))
    }

    pub fn advance(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        template: &str,
        delta: i64,
        accept: &dyn Fn(&MissionDef) -> bool,
    ) -> RuleResult<usize> {
        let last = last_refresh_ts(state);
        if delta <= 0 || game_day_key(last) != game_day_key(now) {
            return Ok(0);
        }
        struct AuthoredGroup(Option<GroupDef>);
        let group = pkg.cached_projection(|| AuthoredGroup(load_group(pkg, GROUP)));
        let Some(group) = group
            .0
            .as_ref()
            .filter(|group| group.ty == DAILY && group.is_open(now))
        else {
            return Ok(0);
        };
        if daily_mission_group(pkg, now) != GROUP {
            return Ok(0);
        }
        let mut definitions = Vec::new();
        for id in &group.mission_ids {
            let Some(meta) =
                meta_of(pkg, id).filter(|meta| meta.ty == DAILY && meta.mission_group == GROUP)
            else {
                return Ok(0);
            };
            if meta.template == template && accept(&meta) {
                definitions.push(meta);
            }
        }
        definitions.sort_unstable_by_key(target_of);
        let Some(head) = definitions.first() else {
            return Ok(0);
        };
        if !head.pre_mission_ids.is_empty()
            || target_of(head) <= 0
            || state_of(state, DAILY, &head.id) == 0
            || definitions.windows(2).any(|pair| {
                pair[1].pre_mission_ids.len() != 1
                    || pair[1].pre_mission_ids[0] != pair[0].id
                    || target_of(&pair[0]) >= target_of(&pair[1])
            })
        {
            return Ok(0);
        }
        let cap = definitions.last().map_or(0, target_of);
        let mut current = ext_get_i64(state, &counter_path(template)).unwrap_or(0);
        let mut active = None;
        for meta in definitions {
            let progress = saved_value(state, &meta);
            current = current.max(progress);
            if state_of(state, DAILY, &meta.id) == MISSION_STATE_ACTIVE {
                if active.is_some() {
                    return Ok(0);
                }
                active = Some((meta, progress));
            }
        }
        let (meta, progress) = some_or!(active, return Ok(0));
        let value = current.saturating_add(delta).min(cap);
        let counter_changed =
            value > current && ext_set_i64(state, &counter_path(template), value)?;
        let target = target_of(&meta);
        let node_changed = write_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target,
            progress.max(value.min(target)),
        )?;
        Ok(usize::from(counter_changed || node_changed))
    }
}
pub mod collection;
mod definitions;
mod events;
mod execution;
pub mod mission_only;

pub use definitions::*;
pub use events::*;
pub use execution::{
    claim_progress, claim_status, claimable_progress, tracking, ClaimGate, MissionExecutor, MissionStatus,
    MissionTemplate, ProgressUpdate,
};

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
pub use crate::tables::ACTIVITY_TABLE;
const ACTIVITY_MISSION_FIELD: &str = "MissionData";
pub const ACTIVITY_MISSION_TYPE: &str = "ACTIVITY";
const MISSION_TYPE_ENUM: &str = dtnext_data::enums::MISSION_TYPE;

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
    state.get_i64_or_zero(&[path[0], path[1], path[2], path[3], "state"])
}

pub use crate::activity::stage_state;

pub fn stage_complete_times(state: &mut PlayerState, stage_id: &str) -> i64 {
    state.get_i64_or_zero(&["dungeon", "stages", stage_id, "completeTimes"])
}

/// 独立累计值优先于关卡存档。演习、突袭等无法区分场次的目标保留原进度。
pub fn counter_or_stage_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    if let Some(value) = act3d0_daily::cumulative(state, meta) {
        return Some(value);
    }
    let stages = meta.param.get(1)?;
    match meta.template.as_str() {
        "CompleteMainStage" => Some(stage_complete_times(state, stages).min(target_of(meta))),
        "CompleteStage" if param_at(meta, 0) == "0" => {
            let times = stages
                .split('^')
                .filter_map(|id| stage_cleared(state, id).then(|| stage_complete_times(state, id)))
                .sum::<i64>();
            Some(times.min(target_of(meta)))
        }
        "CompleteAnyStage" => {
            let required = int_or(meta.param.get(2)?, 2).min(3);
            Some(i64::from(
                stages
                    .split('^')
                    .any(|id| stage_state(state, id) >= required),
            ))
        }
        _ => None,
    }
}

pub fn int_or(text: &str, default: i64) -> i64 {
    text.parse::<i64>().unwrap_or(default)
}

pub fn is_unlocked(state: &mut PlayerState, pkg: &Package, mission_id: &str) -> bool {
    let meta = some_or!(meta_of(pkg, mission_id), return false);
    conditions_met(state, pkg, &meta)
}

// 旧日常组没有前置。解锁判定不需要展开整组的成员和奖励。
pub fn group_dependency<'a>(pkg: &'a Package, group: &str) -> Option<&'a str> {
    pkg.record(MISSION_TABLE, "MissionGroups", group)?
        .nonempty_str("PreMissionGroup")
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
            state_of(state, definitions::mission_type(pkg, &row), pre)
        } else {
            return false;
        };
        if phase != MISSION_STATE_CLAIMED {
            return false;
        }
    }
    match meta.unlock_condition.as_str() {
        "" => true,
        "StageCondition" => match meta.unlock_param.as_slice() {
            [minimum, id, ..] => stage_state(state, id) >= int_or(minimum, 1),
            _ => false,
        },
        _ => false,
    }
}

pub fn group_unlocked(state: &mut PlayerState, group: &GroupDef) -> bool {
    group.pre_mission_group.is_empty()
        || state.get_i64(&["mission", "missionGroups", &group.pre_mission_group]) == Some(1)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct MissionProgress {
    pub target: i64,
    pub value: i64,
}

impl MissionProgress {
    pub fn saved_or_initial(state: &mut PlayerState, meta: &MissionDef) -> Self {
        first_progress(state, meta).unwrap_or_else(|| Self { target: target_of(meta), value: 0 })
    }

    pub fn required(self, meta: &MissionDef) -> i64 {
        MissionTarget::new(meta, self.target).required()
    }

    fn reached(self, meta: &MissionDef) -> bool {
        MissionTarget::new(meta, self.target).reached(self.value)
    }

    pub fn write(self, state: &mut PlayerState, meta: &MissionDef, phase: i64) -> RuleResult<bool> {
        let target = MissionTarget::new(meta, self.target);
        let value = target.team_requirement.map_or(self.value, |cap| self.value.clamp(0, cap));
        write_mission_node(state, &meta.ty, &meta.id, phase, target.display, value)
    }

    fn from_entry(entry: &Value) -> Self {
        Self {
            target: entry.field_i64("target").unwrap_or(0),
            value: entry.field_i64("value").unwrap_or(0),
        }
    }
}

enum SavedProgress {
    Single(MissionProgress),
    Other(Vec<Value>),
}

impl SavedProgress {
    fn read(row: &dtnext_state::ObjectRow<'_>) -> Self {
        let Some(raw) = row.array_json("progress") else {
            return Self::Other(Vec::new());
        };
        // serde 也接受按字段顺序编码的数组，旧档中的非对象条目应按缺字段处理。
        if raw.starts_with(b"[{") {
            if let Ok([progress]) = serde_json::from_slice::<[MissionProgress; 1]>(raw) {
                return Self::Single(progress);
            }
        }
        match row.get_value("progress") {
            Some(Value::Array(entries)) => Self::Other(entries),
            _ => Self::Other(Vec::new()),
        }
    }

    fn first(&self) -> Option<MissionProgress> {
        match self {
            Self::Single(progress) => Some(*progress),
            Self::Other(entries) => entries.first().map(MissionProgress::from_entry),
        }
    }

    fn single(&self) -> Option<MissionProgress> {
        match self {
            Self::Single(progress) => Some(*progress),
            Self::Other(entries) => {
                let [entry] = entries.as_slice() else { return None };
                Some(MissionProgress {
                    target: entry.field_i64("target")?,
                    value: entry.field_i64("value")?,
                })
            }
        }
    }

    fn matches(&self, expected: MissionProgress) -> bool {
        match self {
            Self::Single(progress) => *progress == expected,
            Self::Other(entries) => {
                matches!(entries.as_slice(), [Value::Object(entry)] if entry.len() == 2)
                    && self.single() == Some(expected)
            }
        }
    }
}

fn progress_at(state: &mut PlayerState, bucket: &str, id: &str) -> Option<SavedProgress> {
    Some(SavedProgress::read(&state.object_row(&state_path(bucket, id))?))
}

pub fn first_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<MissionProgress> {
    progress_at(state, &meta.ty, &meta.id)?.first()
}

pub fn single_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<MissionProgress> {
    progress_at(state, &meta.ty, &meta.id)?.single()
}

pub fn saved_value_at(state: &mut PlayerState, bucket: &str, id: &str) -> i64 {
    progress_at(state, bucket, id)
        .and_then(|saved| saved.first())
        .map_or(0, |progress| progress.value)
}

pub fn saved_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    saved_value_at(state, &meta.ty, &meta.id)
}

fn completed_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<MissionProgress> {
    let progress = progress_at(state, &meta.ty, &meta.id)?;
    let first = progress.first()?;
    if !first.reached(meta) {
        return None;
    }
    if let SavedProgress::Other(entries) = progress {
        if entries.iter().skip(1).any(|entry| !MissionProgress::from_entry(entry).reached(meta)) {
            return None;
        }
    }
    Some(first)
}

pub fn progress_full(state: &mut PlayerState, meta: &MissionDef) -> bool {
    completed_progress(state, meta).is_some()
}

pub fn repair_mission_progress(state: &mut PlayerState, meta: &MissionDef) -> RuleResult<bool> {
    let Some(row) = state.object_row(&state_path(&meta.ty, &meta.id)) else {
        return Ok(false);
    };
    let Some(phase @ (MISSION_STATE_LOCKED | MISSION_STATE_ACTIVE | MISSION_STATE_CLAIMED)) =
        row.get_i64("state")
    else {
        return Ok(false);
    };
    let saved = SavedProgress::read(&row);
    if saved.single().is_some_and(|entry| entry.target > 0 && entry.value >= 0) {
        return Ok(false);
    }
    // 只能合并完全相同的重复条目，不把不同子目标压成第一项。
    if let SavedProgress::Other(entries) = &saved {
        if entries.windows(2).any(|pair| pair[0] != pair[1]) {
            return Ok(false);
        }
    }
    let mut progress = saved.first().unwrap_or_default();
    if progress.target <= 0 {
        progress.target = target_of(meta).max(1);
    }
    let minimum = if phase == MISSION_STATE_CLAIMED { progress.required(meta) } else { 0 };
    progress.value = progress.value.max(minimum);
    progress.write(state, meta, phase)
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

/// 历史存档可能重复保存同一条 progress，写回时归一。
pub fn set_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> RuleResult<bool> {
    let target = MissionTarget::new(meta, target.max(1));
    write_mission_node(
        state,
        &meta.ty,
        &meta.id,
        node_state,
        target.display,
        value.clamp(0, target.required()),
    )
}

pub fn write_node(
    state: &mut PlayerState,
    meta: &MissionDef,
    node_state: i64,
    target: i64,
    value: i64,
) -> RuleResult<bool> {
    MissionProgress { target, value }.write(state, meta, node_state)
}

pub fn mission_node(node_state: i64, target: i64, value: i64) -> Value {
    json!({
        "state": node_state,
        "progress": [MissionProgress { target, value }],
    })
}

/// 只识别完整的单目标 0/1 节点。额外字段和旧格式仍走原值比较与修复。
pub fn binary_progress(row: &dtnext_state::ObjectRow<'_>, phase: i64) -> Option<i64> {
    static PROGRESS: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
    if row.field_count() != Some(2) || row.get_i64("state") != Some(phase) {
        return None;
    }
    let raw = row.array_json("progress")?;
    let values = PROGRESS.get_or_init(|| {
        [0, 1].map(|value| {
            serde_json::to_vec(&mission_node(MISSION_STATE_ACTIVE, 1, value)["progress"])
                .expect("numeric mission progress")
        })
    });
    values
        .iter()
        .position(|progress| progress == raw)
        .map(|value| value as i64)
}

pub fn write_mission_node(
    state: &mut PlayerState,
    bucket: &str,
    mission_id: &str,
    node_state: i64,
    target: i64,
    value: i64,
) -> RuleResult<bool> {
    let path = state_path(bucket, mission_id);
    if state.object_row(&path).is_some_and(|row| {
        row.field_count() == Some(2)
            && row.get_i64("state") == Some(node_state)
            && SavedProgress::read(&row).matches(MissionProgress { target, value })
    }) {
        return Ok(false);
    }
    state.set_value(&path, mission_node(node_state, target, value))?;
    Ok(true)
}

pub fn add_progress(
    state: &mut PlayerState,
    pkg: &Package,
    template: MissionTemplate,
    delta: i64,
) -> RuleResult<usize> {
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
) -> RuleResult<usize> {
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
        "CompleteStageAnyType"
        | "EnemyKillInAnyStage"
        | "BuyShopItem"
        | "DeliveryOrder"
        | "GainIntimacy"
        | "ManufactureItem"
        | "RecoverCharBaseAp" => Some(1),
        "StageWithEnemyKill" if meta.param.len() == 2 => Some(1),
        _ => None,
    }
}

pub fn periodic_predecessor<'a>(
    meta: &MissionDef,
    definitions: &'a HashMap<String, Arc<MissionDef>>,
) -> Option<&'a MissionDef> {
    let [id] = meta.pre_mission_ids.as_slice() else {
        return None;
    };
    let slot = periodic_counter_slot(meta)?;
    let prior = definitions.get(id)?;
    (prior.ty == meta.ty
        && prior.mission_group == meta.mission_group
        && prior.template == meta.template
        && prior.param.len() == meta.param.len()
        && prior
            .param
            .iter()
            .zip(&meta.param)
            .enumerate()
            .all(|(i, (a, b))| i == slot || a == b)
        && target_of(prior) < target_of(meta))
    .then_some(prior)
}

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
        for (mission_id, row) in pkg.records(MISSION_TABLE, "Missions") {
            let meta = meta_from_record(pkg, mission_id, &row, None);
            if meta.ty == "SUB" && !meta.mission_group.is_empty() {
                groups
                    .entry(meta.mission_group.clone())
                    .or_default()
                    .ids
                    .push(mission_id.to_owned());
            }
            definitions.insert(mission_id.to_owned(), Arc::new(meta));
        }
        for (group, SubGroup { ids, gated_head }) in &mut groups {
            ids.sort_by(|a, b| suffix_of(a).cmp(&suffix_of(b)).then_with(|| a.cmp(b)));
            *gated_head = ids
                .first()
                .and_then(|id| definitions.get(id))
                .cloned()
                .filter(|head| {
                    !head.unlock_condition.is_empty()
                        || !head.pre_mission_ids.is_empty()
                        || group_dependency(pkg, group).is_some()
                });
        }
        // 延后领取时，链头仍需记录后续各档所需的累计量。按目标递减传播，不依赖任务 ID 排序。
        let mut chain: Vec<_> = definitions
            .values()
            .filter_map(|meta| periodic_predecessor(meta, &definitions).map(|prior| (meta, prior)))
            .collect();
        chain.sort_by_key(|(meta, _)| std::cmp::Reverse(target_of(meta)));
        let mut periodic_limits = HashMap::<String, i64>::new();
        for (meta, prior) in chain {
            let limit = periodic_limits
                .get(&meta.id)
                .copied()
                .unwrap_or_else(|| target_of(meta));
            periodic_limits
                .entry(prior.id.clone())
                .and_modify(|v| *v = (*v).max(limit))
                .or_insert(limit);
        }
        let mut by_template = HashMap::<MissionTemplate, Vec<Arc<MissionDef>>>::new();
        let mut weekly = Vec::new();
        let mut weekly_by_group = HashMap::<String, Vec<Arc<MissionDef>>>::new();
        let mut unlockable =
            HashMap::<String, std::collections::BTreeMap<Arc<str>, Arc<MissionDef>>>::new();
        let mut ordered: Vec<_> = definitions.values().collect();
        ordered.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        for meta in ordered {
            if meta.ty == WEEKLY_MISSION_TYPE {
                weekly.push(Arc::clone(meta));
                weekly_by_group
                    .entry(meta.mission_group.clone())
                    .or_default()
                    .push(Arc::clone(meta));
            }
            if !meta.pre_mission_ids.is_empty()
                || !meta.unlock_condition.is_empty()
                || meta.ty == "SUB"
                || group_dependency(pkg, &meta.mission_group).is_some()
            {
                unlockable
                    .entry(meta.ty.clone())
                    .or_default()
                    .insert(Arc::from(meta.id.as_str()), Arc::clone(meta));
            }
            if !uses_independent_counter(meta) {
                if let Some(template) = MissionTemplate::parse(&meta.template) {
                    by_template
                        .entry(template)
                        .or_default()
                        .push(Arc::clone(meta));
                }
            }
        }
        MissionIndex {
            definitions,
            groups,
            by_template,
            weekly,
            weekly_by_group,
            unlockable,
            periodic_limits,
        }
    })
}

impl MissionIndex {
    pub fn definition(&self, id: &str) -> Option<Arc<MissionDef>> {
        self.definitions.get(id).cloned()
    }

    pub fn weekly_in_group(&self, group: &str) -> &[Arc<MissionDef>] {
        self.weekly_by_group
            .get(group)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn unlock_candidates(
        &self,
        state: &mut PlayerState,
        bucket: &str,
    ) -> Vec<(Arc<str>, Arc<MissionDef>)> {
        let path = ["mission", "missions", bucket];
        let Some(indexed) = self.unlockable.get(bucket) else {
            return Vec::new();
        };
        if indexed.len() < state.object_len(&path).unwrap_or(0) {
            return indexed
                .iter()
                .filter(|(id, _)| {
                    state
                        .object_row(&state_path(bucket, id))
                        .and_then(|row| row.get_i64("state"))
                        == Some(MISSION_STATE_LOCKED)
                })
                .map(|(id, meta)| (Arc::clone(id), Arc::clone(meta)))
                .collect();
        }
        let mut out = Vec::new();
        if let Some(rows) = state.object_rows(&path) {
            for (id, row) in rows {
                if row.get_i64("state") != Some(MISSION_STATE_LOCKED) {
                    continue;
                }
                let meta = indexed.get(id).cloned();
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
                // 特勤训练等独立任务表不参与通用回算。
                if let Some(meta) = self.definition(id) {
                    tasks.push((Arc::clone(id), meta));
                }
            }
        }
        tasks.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        tasks
    }
}

pub fn last_refresh_ts(state: &mut PlayerState) -> i64 {
    state.get_i64_or_zero(&LAST_REFRESH_PATH)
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

/// 换日先清理独立计数。上层完成任务播种与兑换档位重建后才更新刷新锚。
pub fn begin_period_reset(state: &mut PlayerState, now: i64) -> RuleResult<Option<PeriodReset>> {
    let last = last_refresh_ts(state);
    if !refresh_due(last, now) {
        return Ok(None);
    }
    Ok(Some(PeriodReset {
        changed: act3d0_daily::reset(state)?,
        weekly: last <= 0 || game_week_key(last) < game_week_key(now),
    }))
}

// 历史任务活动允许起点为零。
fn mission_window<'a>(
    pkg: &'a Package,
    id: &str,
    family: &str,
) -> Option<(Record<'a>, i64, i64, i64)> {
    let basic = pkg.record(ACTIVITY_TABLE, "BasicInfo", id)?;
    if pkg.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?) != Some(family) {
        return None;
    }
    let (start, end, claim) = ActivityWindow::from_fields(basic)?.bounds();
    (0 <= start && start <= end && end <= claim).then_some((basic, start, end, claim))
}

fn activity_mission_list(pkg: &Package) -> Option<dtnext_data::List<'_>> {
    pkg.root(ACTIVITY_TABLE)?
        .list(ACTIVITY_MISSION_FIELD)
}

fn activity_mission_rows(pkg: &Package) -> impl Iterator<Item = Record<'_>> {
    activity_mission_list(pkg)
        .into_iter()
        .flat_map(dtnext_data::List::records)
}

pub fn group_mission_rows<'a>(
    pkg: &'a Package,
    group_id: &'a str,
) -> impl Iterator<Item = Record<'a>> + 'a {
    activity_mission_rows(pkg).filter(move |row| row.str("MissionGroup") == Some(group_id))
}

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
    let root = pkg.root(ACTIVITY_TABLE)?;
    let group = root.list("MissionGroup")?.find_by_str("Id", group_id)?;
    Some(GroupDef::from_record(pkg, &group, ACTIVITY_MISSION_TYPE))
}

pub fn activity_missions(pkg: &Package, group_id: &str) -> Option<(GroupDef, Vec<MissionDef>)> {
    let group = activity_group(pkg, group_id)?;
    let missions = activity_group_members(pkg, group_id, &group, true)?.collect();
    Some((group, missions))
}

fn activity_group_members<'a>(
    pkg: &'a Package,
    group_id: &'a str,
    group: &'a GroupDef,
    with_rewards: bool,
) -> Option<impl Iterator<Item = MissionDef> + 'a> {
    let rows = activity_mission_list(pkg)?.records();
    Some(rows
        .filter(move |row| row.str("MissionGroup") == Some(group_id))
        .filter(move |row| {
            row.str("Id")
                .is_some_and(|id| group.mission_ids.iter().any(|member| member == id))
        })
        .filter_map(move |row| activity_definition(pkg, &row, with_rewards)))
}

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
        .array_items()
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

pub fn ensure_group_marker(state: &mut PlayerState, id: &str) -> RuleResult {
    let path = ["mission", "missionGroups", id];
    if !state.contains(&path) {
        state.set_i64(&path, 0)?;
    }
    Ok(())
}

pub fn advance_auto_activity_mission(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    meta: &MissionDef,
    target: i64,
    delta: i64,
) -> RuleResult<bool> {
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
) -> RuleResult {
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
