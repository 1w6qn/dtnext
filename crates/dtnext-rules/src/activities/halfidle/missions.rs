use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::{EXT_PARTITION, PlayerState};
use serde_json::{Value, json};

use crate::{RuleError, mission::MissionDef};

use super::{Content, ID, entries};

const CLIENT_STATE: &[&str] = &["activity", "HALFIDLE_VERIFY1", ID];
const FAMILY: &str = "halfidle";
const PROGRESS: &str = "missionProgress";
const BOSS_KILLED: i64 = 2;

pub(super) fn battle_event(
    state: &mut PlayerState,
    stage_id: &str,
    progress: i64,
    boss_state: i64,
    skills: &BTreeMap<String, i64>,
    damage: &BTreeMap<String, i64>,
) -> Result<(), RuleError> {
    highest(state, "stage", stage_id, progress.clamp(0, 100))?;
    if boss_state == BOSS_KILLED {
        highest(state, "boss", stage_id, progress.clamp(0, 100))?;
    }
    add_counts(state, "skills", skills)?;
    add_counts(state, "damage", damage)
}

pub(super) fn gain_items(
    state: &mut PlayerState,
    items: &BTreeMap<String, i64>,
) -> Result<(), RuleError> {
    add_counts(state, "items", items)
}

pub(super) fn evolve(state: &mut PlayerState, char_id: &str, phase: i64) -> Result<(), RuleError> {
    highest(state, "elite", char_id, phase)
}

pub(super) fn sync(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    crate::mission::refresh_halfidle_missions(state, pkg, now)?;
    let medals = crate::medal_progress::settle_ungrouped_activity_medals(state, pkg, now, ID)?;
    if medals.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![
        json!({ "path": "medalFinish", "payload": { "idList": medals } }),
    ])
}

pub(crate) fn active(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    super::rewarding(pkg, now) && super::entered(state) && state.contains(CLIENT_STATE)
}

fn highest(
    state: &mut PlayerState,
    category: &str,
    key: &str,
    value: i64,
) -> Result<(), RuleError> {
    let path = [EXT_PARTITION, FAMILY, PROGRESS, category, key];
    if value > state.get_i64(&path).unwrap_or(0) {
        state.set_i64(&path, value)?;
    }
    Ok(())
}

fn add_counts(
    state: &mut PlayerState,
    category: &str,
    counts: &BTreeMap<String, i64>,
) -> Result<(), RuleError> {
    for (key, value) in counts.iter().filter(|(_, value)| **value > 0) {
        let path = [EXT_PARTITION, FAMILY, PROGRESS, category, key.as_str()];
        let previous = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, previous.saturating_add(*value))?;
    }
    Ok(())
}

pub(crate) struct Progress {
    client: Value,
    recorded: Value,
    baselines: BTreeMap<String, i64>,
    seed_baselines: bool,
}

impl Progress {
    pub(crate) fn read(state: &mut PlayerState) -> Self {
        let client = state.get(CLIENT_STATE).unwrap_or_default();
        let recorded = state
            .get(&[EXT_PARTITION, FAMILY, PROGRESS])
            .unwrap_or_default();
        let seed_baselines = recorded.get("baselines").is_none();
        let baselines = recorded["baselines"]
            .as_object()
            .into_iter()
            .flat_map(|map| {
                map.iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_i64()?)))
            })
            .collect();
        Self {
            client,
            recorded,
            baselines,
            seed_baselines,
        }
    }

    pub(crate) fn save_baselines(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        if self.seed_baselines {
            state.set_value(
                &[EXT_PARTITION, FAMILY, PROGRESS, "baselines"],
                json!(self.baselines),
            )?;
            for (id, phase) in self.roster_elites() {
                evolve(state, id, phase)?;
            }
        }
        Ok(())
    }

    pub(crate) fn task(
        &mut self,
        pkg: &Package,
        meta: &MissionDef,
        previous: i64,
    ) -> Option<(i64, i64)> {
        let param = |index: usize| meta.param.get(index).map_or("", String::as_str);
        if meta.template_type != "0" || param(0) != "0" {
            return None;
        }
        match meta.template.as_str() {
            "Act1HalfidleFinishStageWithConditions" => {
                let minimum = param(2).parse().ok()?;
                let progress = self.stage_progress(param(1), !param(3).is_empty());
                Some((1, i64::from(progress >= minimum)))
            }
            "Act1halfidleAchieveMaxRate" => {
                let minimum = param(2).parse().ok()?;
                Some((1, i64::from(self.max_rate_count(pkg, param(1))? >= minimum)))
            }
            "Act1HalfidleUpgradeChar" => Some((
                param(1).parse().ok()?,
                self.elite_count(param(3).parse().ok()?),
            )),
            "Act1HalfidleGainItems" => {
                let total = count(&self.recorded["items"][param(2)]);
                Some((
                    param(1).parse().ok()?,
                    self.with_baseline(meta, previous, total),
                ))
            }
            "Act1halfidleFinishStageWithCharAction" => {
                let category = match param(3) {
                    "0" => "damage",
                    "1" => "skills",
                    _ => return None,
                };
                let wanted: BTreeSet<_> = param(1).split(',').map(str::trim).collect();
                let total = wanted
                    .into_iter()
                    .map(|profession| count(&self.recorded[category][profession]))
                    .fold(0, i64::saturating_add);
                Some((
                    param(2).parse().ok()?,
                    self.with_baseline(meta, previous, total),
                ))
            }
            _ => None,
        }
    }

    fn with_baseline(&mut self, meta: &MissionDef, previous: i64, total: i64) -> i64 {
        // 官服导入档保留任务节点，但不会携带分职业、分物品的私服累计计数。
        if self.seed_baselines && previous > 0 {
            self.baselines.insert(meta.id.clone(), previous);
        }
        self.baselines
            .get(&meta.id)
            .copied()
            .unwrap_or(0)
            .saturating_add(total)
    }

    fn stage_progress(&self, stage_id: &str, needs_boss: bool) -> i64 {
        let category = if needs_boss { "boss" } else { "stage" };
        let best = count(&self.recorded[category][stage_id]);
        let latest = &self.client["settleInfo"];
        if latest["stageId"].as_str() == Some(stage_id)
            && (!needs_boss || count(&latest["bossState"]) == BOSS_KILLED)
        {
            best.max(count(&latest["progress"]))
        } else {
            best
        }
    }

    pub(crate) fn elite_count(&self, phase: i64) -> i64 {
        let mut reached: BTreeSet<&str> = self.recorded["elite"]
            .as_object()
            .into_iter()
            .flat_map(|chars| chars.iter())
            .filter_map(|(id, value)| (count(value) >= phase).then_some(id.as_str()))
            .collect();
        reached.extend(
            self.roster_elites()
                .filter_map(|(id, elite)| (elite >= phase).then_some(id)),
        );
        reached.len() as i64
    }

    fn roster_elites(&self) -> impl Iterator<Item = (&str, i64)> {
        self.client["troop"]["char"]
            .as_object()
            .into_iter()
            .flat_map(|roster| roster.values())
            .filter_map(|member| {
                Some((member["charId"].as_str()?, member["evolvePhase"].as_i64()?))
            })
    }

    pub(crate) fn killed_boss(&self, stage_id: &str) -> bool {
        count(&self.client["stage"][stage_id]["bossState"]) == BOSS_KILLED
    }

    fn max_rate_count(&self, pkg: &Package, stage_id: &str) -> Option<i64> {
        let stage = Content::load(pkg)?.stage(stage_id)?;
        let production = stage.list("ProductionData");
        let reached = |rate: &Value| {
            entries(production)
                .filter_map(|(id, row)| Some((id, row.i64("EfficiencyMax")?)))
                .filter(|(id, maximum)| *maximum > 0 && count(&rate[*id]) >= *maximum)
                .count() as i64
        };
        let installed = reached(&self.client["stage"][stage_id]["rate"]);
        let latest = &self.client["settleInfo"];
        let candidate = if latest["stageId"].as_str() == Some(stage_id) {
            reached(&latest["rate"])
        } else {
            0
        };
        Some(installed.max(candidate))
    }
}

fn count(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}
