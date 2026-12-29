use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::prelude::{Package, PlayerState};

use super::{
    act3d0_daily, group_dependency, meta_from_record, state_of, target_of, MissionDef,
    MissionTemplate, MISSION_STATE_LOCKED, MISSION_TABLE, WEEKLY_MISSION_TYPE,
};

pub struct MissionIndex {
    pub definitions: HashMap<String, Arc<MissionDef>>,
    pub(super) by_template: HashMap<MissionTemplate, Vec<Arc<MissionDef>>>,
    pub weekly: Vec<Arc<MissionDef>>,
    weekly_by_group: HashMap<String, Vec<Arc<MissionDef>>>,
    unlockable: HashMap<String, BTreeMap<Arc<str>, Arc<MissionDef>>>,
    pub(super) periodic_limits: HashMap<String, i64>,
    pub groups: BTreeMap<String, SubGroup>,
}

#[derive(Default)]
pub struct SubGroup {
    pub ids: Vec<String>,
    pub gated_head: Option<Arc<MissionDef>>,
}

pub fn mission_index(pkg: &Package) -> Arc<MissionIndex> {
    pkg.cached_projection(|| MissionIndex::build(pkg))
}

impl MissionIndex {
    fn build(pkg: &Package) -> Self {
        let mut definitions = HashMap::new();
        let mut groups = BTreeMap::<String, SubGroup>::new();
        for (id, row) in pkg.records(MISSION_TABLE, "Missions") {
            let Some(meta) = meta_from_record(id, &row, None) else {
                continue;
            };
            if meta.ty == "SUB" && !meta.mission_group.is_empty() {
                groups
                    .entry(meta.mission_group.clone())
                    .or_default()
                    .ids
                    .push(id.to_owned());
            }
            definitions.insert(id.to_owned(), Arc::new(meta));
        }
        for (group, sub) in &mut groups {
            sub.resolve_head(pkg, group, &definitions);
        }
        let mut index = Self {
            periodic_limits: periodic_limits(&definitions),
            definitions,
            groups,
            by_template: HashMap::new(),
            weekly: Vec::new(),
            weekly_by_group: HashMap::new(),
            unlockable: HashMap::new(),
        };
        index.index_in_id_order(pkg);
        index
    }

    fn index_in_id_order(&mut self, pkg: &Package) {
        let mut ordered: Vec<_> = self.definitions.values().collect();
        ordered.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        for meta in ordered {
            if meta.ty == WEEKLY_MISSION_TYPE {
                self.weekly.push(Arc::clone(meta));
                self.weekly_by_group
                    .entry(meta.mission_group.clone())
                    .or_default()
                    .push(Arc::clone(meta));
            }
            if meta.ty == "SUB" || has_prerequisite(pkg, &meta.mission_group, meta) {
                self.unlockable
                    .entry(meta.ty.clone())
                    .or_default()
                    .insert(Arc::from(meta.id.as_str()), Arc::clone(meta));
            }
            if uses_independent_counter(meta) {
                continue;
            }
            if let Some(template) = MissionTemplate::parse(&meta.template) {
                self.by_template
                    .entry(template)
                    .or_default()
                    .push(Arc::clone(meta));
            }
        }
    }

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
        let Some(indexed) = self.unlockable.get(bucket) else {
            return Vec::new();
        };
        if indexed.len()
            < state
                .object_len(&["mission", "missions", bucket])
                .unwrap_or(0)
        {
            return indexed
                .iter()
                .filter(|(id, _)| state_of(state, bucket, id) == MISSION_STATE_LOCKED)
                .map(|(id, meta)| (Arc::clone(id), Arc::clone(meta)))
                .collect();
        }
        saved_candidates(state, bucket, Some(MISSION_STATE_LOCKED), |id| {
            indexed.get(id).cloned()
        })
    }

    pub fn candidates(
        &self,
        state: &mut PlayerState,
        bucket: &str,
        phase: Option<i64>,
    ) -> Vec<(Arc<str>, Arc<MissionDef>)> {
        // 特勤训练等独立任务表不参与通用回算。
        saved_candidates(state, bucket, phase, |id| self.definition(id))
    }
}

fn saved_candidates(
    state: &mut PlayerState,
    bucket: &str,
    phase: Option<i64>,
    lookup: impl Fn(&str) -> Option<Arc<MissionDef>>,
) -> Vec<(Arc<str>, Arc<MissionDef>)> {
    let Some(rows) = state.object_rows(&["mission", "missions", bucket]) else {
        return Vec::new();
    };
    let mut tasks = Vec::new();
    for (id, row) in rows {
        if phase.is_some_and(|expected| row.get_i64("state") != Some(expected)) {
            continue;
        }
        if let Some(meta) = lookup(id) {
            tasks.push((Arc::clone(id), meta));
        }
    }
    tasks.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    tasks
}

impl SubGroup {
    fn resolve_head(
        &mut self,
        pkg: &Package,
        group: &str,
        definitions: &HashMap<String, Arc<MissionDef>>,
    ) {
        self.ids
            .sort_by(|a, b| suffix_of(a).cmp(&suffix_of(b)).then_with(|| a.cmp(b)));
        self.gated_head = self
            .ids
            .first()
            .and_then(|id| definitions.get(id))
            .filter(|head| has_prerequisite(pkg, group, head))
            .cloned();
    }
}

fn has_prerequisite(pkg: &Package, group: &str, meta: &MissionDef) -> bool {
    !meta.unlock_condition.is_empty()
        || !meta.pre_mission_ids.is_empty()
        || group_dependency(pkg, group).is_some()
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

// 周期任务的前置约束领取顺序。仅同组同条件、单前置且阈值递增的累计任务共享计数。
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

// 延后领取时链头仍需累计至后续最高档。按目标递减传播，不依赖任务 ID 排序。
fn periodic_limits(definitions: &HashMap<String, Arc<MissionDef>>) -> HashMap<String, i64> {
    let mut chain: Vec<_> = definitions
        .values()
        .filter_map(|meta| {
            let prior = periodic_predecessor(meta, definitions)?;
            Some((target_of(meta), meta.id.as_str(), prior.id.as_str()))
        })
        .collect();
    chain.sort_by_key(|(target, _, _)| Reverse(*target));
    let mut limits = HashMap::<String, i64>::new();
    for (target, id, prior) in chain {
        let limit = limits.get(id).copied().unwrap_or(target);
        limits
            .entry(prior.to_owned())
            .and_modify(|v| *v = (*v).max(limit))
            .or_insert(limit);
    }
    limits
}
