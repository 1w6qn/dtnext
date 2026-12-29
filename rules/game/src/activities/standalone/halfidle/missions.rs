use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::mission::MissionDef;
use dtnext_state::{EXT_PARTITION, ObjectRow, ObjectSnapshot};
use std::borrow::Cow;
use super::{Content, EXT, ID, SAVE, TYPE, entries};

const PROGRESS: &str = "missionProgress";
const BOSS_KILLED: i64 = 2;

pub(super) fn battle_event(
    state: &mut PlayerState,
    stage_id: &str,
    progress: i64,
    boss_state: i64,
    skills: &BTreeMap<String, i64>,
    damage: &BTreeMap<String, i64>,
) -> RuleResult {
    highest(state, "stage", stage_id, progress)?;
    if boss_state == BOSS_KILLED {
        highest(state, "boss", stage_id, progress)?;
    }
    add_counts(state, "skills", skills)?;
    add_counts(state, "damage", damage)
}

pub(super) fn gain_items(state: &mut PlayerState, items: &BTreeMap<String, i64>) -> RuleResult {
    add_counts(state, "items", items)
}

#[derive(Clone, Copy)]
pub(super) enum Training {
    Elite,
    Skill,
}

impl Training {
    fn category(self) -> &'static str {
        match self {
            Self::Elite => "elite",
            Self::Skill => "skillLevel",
        }
    }

    pub(super) fn record(self, state: &mut PlayerState, char_id: &str, value: i64) -> RuleResult {
        highest(state, self.category(), char_id, value)
    }

    fn roster(self, roster: &ObjectSnapshot) -> impl Iterator<Item = (Cow<'_, str>, i64)> {
        let field = match self {
            Self::Elite => "evolvePhase",
            Self::Skill => "skillLvl",
        };
        roster.entries()
            .filter_map(move |(_, member)| Some((member.get_str("charId")?, member.get_i64(field)?)))
    }

    fn count(self, state: &mut PlayerState, threshold: i64) -> i64 {
        let roster = roster(state);
        let mut reached: BTreeSet<_> = state.object_rows(&[EXT_PARTITION, EXT, PROGRESS, self.category()])
            .into_iter().flatten()
            .filter(|(_, value)| value.as_i64().unwrap_or_default() >= threshold)
            .map(|(id, _)| Cow::Borrowed(id.as_ref()))
            .collect();
        reached.extend(self.roster(&roster)
            .filter_map(|(id, value)| (value >= threshold).then_some(id)));
        reached.len() as i64
    }
}

pub(super) fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    crate::activities::missions::refresh_halfidle_missions(state, pkg, now)?;
    crate::system_push::settle_activity_medals(state, pkg, now, ID)
}

pub(crate) fn active(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    super::rewarding(pkg, now) && super::entered(state) && state.contains(&SAVE)
}

fn highest(state: &mut PlayerState, category: &str, key: &str, value: i64) -> RuleResult {
    let path = [EXT_PARTITION, EXT, PROGRESS, category, key];
    if value > state.get_i64_or_zero(&path) {
        state.set_i64(&path, value)?;
    }
    Ok(())
}

fn add_counts(state: &mut PlayerState, category: &str, counts: &BTreeMap<String, i64>) -> RuleResult {
    for (key, value) in counts.iter().filter(|(_, value)| **value > 0) {
        let path = [EXT_PARTITION, EXT, PROGRESS, category, key.as_str()];
        let previous = state.get_i64_or_zero(&path);
        state.set_i64(&path, previous.saturating_add(*value))?;
    }
    Ok(())
}

pub(super) struct MissionProgress {
    initial_baselines: Option<BTreeMap<String, i64>>,
}

impl MissionProgress {
    pub(super) fn read(state: &mut PlayerState) -> Self {
        let known = state.contains(&[EXT_PARTITION, EXT, PROGRESS, "baselines"]);
        Self { initial_baselines: (!known).then(BTreeMap::new) }
    }

    pub(super) fn save_baselines(self, state: &mut PlayerState) -> RuleResult {
        if let Some(baselines) = self.initial_baselines {
            state.set_value(&[EXT_PARTITION, EXT, PROGRESS, "baselines"], json!(baselines))?;
            let roster = roster(state);
            for training in [Training::Elite, Training::Skill] {
                for (id, value) in training.roster(&roster) {
                    training.record(state, &id, value)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn task(
        &mut self,
        state: &mut PlayerState,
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
                let progress = stage_progress(state, param(1), !param(3).is_empty());
                Some((1, i64::from(progress >= minimum)))
            }
            "Act1halfidleAchieveMaxRate" => {
                let minimum = param(2).parse().ok()?;
                Some((1, i64::from(max_rate_count(state, pkg, param(1))? >= minimum)))
            }
            "Act1HalfidleUpgradeChar" => {
                let training = match param(2) {
                    "0" => Training::Elite,
                    "1" => Training::Skill,
                    _ => return None,
                };
                Some((param(1).parse().ok()?, training.count(state, param(3).parse().ok()?)))
            }
            "Act1HalfidleGainItems" => {
                let total = recorded(state, "items", param(2));
                Some((
                    param(1).parse().ok()?,
                    self.with_baseline(state, meta, previous, total),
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
                    .map(|profession| recorded(state, category, profession))
                    .fold(0, i64::saturating_add);
                Some((
                    param(2).parse().ok()?,
                    self.with_baseline(state, meta, previous, total),
                ))
            }
            _ => None,
        }
    }

    fn with_baseline(
        &mut self,
        state: &mut PlayerState,
        meta: &MissionDef,
        previous: i64,
        total: i64,
    ) -> i64 {
        // 官服导入档保留任务节点，但不会携带分职业、分物品的私服累计计数。
        let baseline = if let Some(baselines) = &mut self.initial_baselines {
            if previous > 0 {
                baselines.insert(meta.id.clone(), previous);
            }
            baselines.get(&meta.id).copied().unwrap_or(0)
        } else {
            recorded(state, "baselines", &meta.id)
        };
        baseline.saturating_add(total)
    }
}

fn recorded(state: &mut PlayerState, category: &str, key: &str) -> i64 {
    state.get_i64_or_zero(&[EXT_PARTITION, EXT, PROGRESS, category, key])
}

fn settlement<'a>(state: &'a mut PlayerState, stage_id: &str) -> Option<ObjectRow<'a>> {
    state.object_row(&["activity", TYPE, ID, "settleInfo"])
        .filter(|row| row.get_str("stageId").as_deref() == Some(stage_id))
}

fn stage_progress(state: &mut PlayerState, stage_id: &str, needs_boss: bool) -> i64 {
    let category = if needs_boss { "boss" } else { "stage" };
    let best = recorded(state, category, stage_id);
    match settlement(state, stage_id) {
        Some(latest) if !needs_boss || latest.get_i64("bossState") == Some(BOSS_KILLED) => {
            best.max(latest.get_i64_or_zero("progress"))
        }
        _ => best,
    }
}

pub(crate) fn elite_count(state: &mut PlayerState, phase: i64) -> i64 {
    Training::Elite.count(state, phase)
}

fn roster(state: &mut PlayerState) -> ObjectSnapshot {
    state.object_snapshot(&["activity", TYPE, ID, "troop", "char"]).unwrap_or_default()
}

pub(crate) fn killed_boss_count(state: &mut PlayerState, wanted: &[String]) -> i64 {
    let stages = state.object_row(&["activity", TYPE, ID, "stage"]);
    wanted.iter().filter(|id| {
        stages.and_then(|rows| rows.member(id))
            .and_then(|stage| stage.get_i64("bossState")) == Some(BOSS_KILLED)
    }).count() as i64
}

fn max_rate_count(state: &mut PlayerState, pkg: &Package, stage_id: &str) -> Option<i64> {
    let stage = Content::load(pkg)?.stage(stage_id)?;
    let production = stage.list("ProductionData");
    let reached = |rate: Option<ObjectRow<'_>>| {
        let Some(rate) = rate else { return 0 };
        entries(production)
            .filter_map(|(id, row)| Some((id, row.i64("EfficiencyMax")?)))
            .filter(|(id, maximum)| *maximum > 0 && rate.get_i64_or_zero(id) >= *maximum)
            .count() as i64
    };
    let installed = reached(state.object_row(&["activity", TYPE, ID, "stage", stage_id, "rate"]));
    let candidate = reached(settlement(state, stage_id).and_then(|latest| latest.member("rate")));
    Some(installed.max(candidate))
}
