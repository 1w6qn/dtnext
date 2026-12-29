use dtnext_rules_core::prelude::*;
use dtnext_rules_core::mission::{
    activity_missions, complete_rewardless_activity_group, conditions_met, group_unlocked, param_at,
    saved_value, state_of, write_node, MissionDef, MissionProgress, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_rules_core::stage::COMPLETE_STATE;
use super::content::{catalog, Catalog, KillScope, Stage, FAMILY};
use super::{BattleCounters, Floor, ID};

fn event_count(counters: &BattleCounters, units: &str, event: &str) -> i64 {
    let mut recorded = units
        .split('^')
        .filter_map(|unit| counters.recorded_events.get(unit)?.get(event))
        .copied()
        .peekable();
    if recorded.peek().is_some() {
        return recorded.fold(0, i64::saturating_add);
    }
    if !matches!(event, "born" | "killed") {
        return counters
            .skill_triggers
            .iter()
            .filter(|(skill, _)| {
                *skill == event
                    || skill
                        .strip_prefix(event)
                        .is_some_and(|suffix| suffix.starts_with('_'))
            })
            .map(|(_, count)| (*count).max(0))
            .fold(0, i64::saturating_add);
    }
    units
        .split('^')
        .filter_map(|unit| counters.events.get(unit)?.get(event))
        .map(|count| (*count).max(0))
        .fold(0, i64::saturating_add)
}

enum Objective<'a> {
    Clear {
        stage: &'a str,
        target: i64,
    },
    ClearWithEvent {
        stage: &'a str,
        units: &'a str,
        event: &'a str,
        count: i64,
    },
    KillEnemies {
        scope: &'a KillScope,
        enemies: &'a str,
        target: i64,
    },
}

impl<'a> Objective<'a> {
    fn from_mission(meta: &'a MissionDef, catalog: &'a Catalog) -> Option<Self> {
        let param = |i| param_at(meta, i);
        let positive = |i| param(i).parse::<i64>().ok().filter(|&count| count > 0);
        Some(match (meta.template.as_str(), param(0)) {
            ("CompleteAnyMulStage", "0") if param(2) == "3" && param(3) == ID => Self::Clear {
                stage: param(1),
                target: 1,
            },
            ("CompleteStageAct", "0") => Self::Clear {
                stage: param(1),
                target: positive(2)?,
            },
            ("CompleteStageCondition", "8") if param(1) == "3" => Self::ClearWithEvent {
                stage: param(2),
                units: param(3),
                event: param(4),
                count: positive(5)?,
            },
            ("StageWithEnemyKill", "2") => Self::KillEnemies {
                scope: catalog.kill_scopes.get(&meta.id)?,
                enemies: param(2),
                target: positive(1)?,
            },
            _ => return None,
        })
    }

    fn target(&self) -> i64 {
        match *self {
            Self::Clear { target, .. } | Self::KillEnemies { target, .. } => target,
            Self::ClearWithEvent { .. } => 1,
        }
    }

    fn battle_delta(&self, stage: &Stage, floor: Floor, won: bool, counters: &BattleCounters) -> i64 {
        match *self {
            Self::ClearWithEvent {
                stage: id,
                units,
                event,
                count,
            } => i64::from(won && stage.id == id && event_count(counters, units, event) >= count),
            Self::KillEnemies { scope, enemies, .. } if scope.matches(stage, floor, won) => {
                event_count(counters, enemies, "killed")
            }
            Self::Clear { .. } | Self::KillEnemies { .. } => 0,
        }
    }

    fn progress(&self, state: &mut PlayerState, previous: i64, battle_delta: i64) -> i64 {
        let value = match *self {
            Self::Clear { stage, .. } => {
                let cleared = state.get_i64(&["activity", FAMILY, ID, "stages", stage, "state"])
                    == Some(COMPLETE_STATE);
                state.get_i64_or_zero(&["activity", FAMILY, ID, "stages", stage, "completeTimes"])
                    .max(i64::from(cleared))
            }
            _ => previous.saturating_add(battle_delta),
        };
        value.min(self.target()).max(previous)
    }
}

fn sync_missions(
    state: &mut PlayerState,
    pkg: &Package,
    catalog: &Catalog,
    progress: impl Fn(&Objective<'_>) -> i64,
) -> RuleResult {
    let (group, missions) =
        activity_missions(pkg, ID).or_internal("罗德岛防御协议缺少活动任务配置")?;
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    let group_path = ["mission", "missionGroups", ID];
    if !state.contains(&group_path) {
        state.set_i64(&group_path, 0)?;
    }
    for meta in &missions {
        if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED || !conditions_met(state, pkg, meta) {
            continue;
        }
        let objective = some_or!(Objective::from_mission(meta, catalog), continue);
        let prior = saved_value(state, meta).max(0);
        let value = objective.progress(state, prior, progress(&objective));
        write_node(state, meta, MISSION_STATE_ACTIVE, objective.target(), value)?;
    }
    complete_rewardless_activity_group(state, ID, &group)
}

pub(super) fn refresh(state: &mut PlayerState, pkg: &Package, catalog: &Catalog, now: i64) -> RuleResult {
    if catalog.rewards_open(now) && catalog.entry_unlocked(state) {
        sync_missions(state, pkg, catalog, |_| 0)?;
    }
    Ok(())
}

pub(super) fn record_battle(
    state: &mut PlayerState,
    pkg: &Package,
    catalog: &Catalog,
    started_at: i64,
    stage: &Stage,
    floor: Floor,
    won: bool,
    counters: &BattleCounters,
) -> RuleResult {
    if catalog.battle_open(started_at) && catalog.entry_unlocked(state) {
        sync_missions(state, pkg, catalog, |objective| {
            objective.battle_delta(stage, floor, won, counters)
        })?;
    }
    Ok(())
}

pub(crate) fn mission_reward_activity(state: &mut PlayerState, package: &Package, now: i64) -> Option<String> {
    let catalog = catalog(package)?;
    (catalog.rewards_open(now) && catalog.entry_unlocked(state)).then(|| catalog.linked_activity.clone())
}

pub(crate) fn claim_progress(
    state: &mut PlayerState,
    package: &Package,
    meta: &MissionDef,
) -> Option<MissionProgress> {
    let data = catalog(package)?;
    let objective = Objective::from_mission(meta, &data)?;
    let previous = match state_of(state, &meta.ty, &meta.id) {
        MISSION_STATE_CLAIMED => return None,
        MISSION_STATE_ACTIVE => saved_value(state, meta).max(0),
        _ => 0,
    };
    Some(MissionProgress {
        target: objective.target(),
        value: objective.progress(state, previous, 0),
    })
}
