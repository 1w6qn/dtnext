use super::super::*;
use dtnext_rules_core::prelude::*;
use crate::{act35side, act38side, act42side::content as gunsmith, act46side};

pub(in crate::activities) fn stage_matches(meta: &MissionDef, stage: &str) -> bool {
    param_at(meta, 1).split('^').any(|id| id == stage)
}

pub(in crate::activities) fn meets_rank(meta: &MissionDef, rank: i64) -> bool {
    let index = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => 2,
        ("CompleteStageAct", "0") => return rank_passed(rank),
        ("CompleteStageAct", "1") => 3,
        _ => return false,
    };
    param_at(meta, index).parse::<i64>().is_ok_and(|min| rank >= min)
}

pub(in crate::activities) fn matches_clear(
    meta: &MissionDef, stage: &str, rank: i64,
) -> bool {
    meets_rank(meta, rank) && stage_matches(meta, stage)
}

pub(in crate::activities) fn initialize_mission(
    state: &mut PlayerState, pkg: &Package, meta: &MissionDef,
) -> RuleResult {
    if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == 0 && conditions_met(state, pkg, meta) {
        set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), 0)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageMissionActivity {
    Carving,
    Firework,
    Rebuild,
}

impl StageMissionActivity {
    pub(crate) const ALL: [Self; 3] = [Self::Carving, Self::Firework, Self::Rebuild];

    pub(crate) fn for_edition(edition: &str) -> Option<Self> {
        match edition {
            act35side::ORIGINAL | act35side::RERUN => Some(Self::Carving),
            act38side::ORIGINAL | act38side::RERUN => Some(Self::Firework),
            act46side::ORIGINAL | act46side::RERUN => Some(Self::Rebuild),
            _ => None,
        }
    }

    pub(crate) fn open_edition(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        include_reward: bool,
    ) -> Option<&'static str> {
        let edition = match self {
            Self::Carving => act35side::edition_at(pkg, now, include_reward),
            Self::Firework => act38side::edition_at(pkg, now, include_reward),
            Self::Rebuild => act46side::edition_at(pkg, now, include_reward),
        };
        edition.filter(|_| dtnext_rules_core::activity::main_entry_cleared(state))
    }

    pub(crate) fn refresh(self, state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let edition = some_or!(self.open_edition(state, pkg, now, true), return Ok(()));
        ClearRule::Ranked.apply(state, pkg, edition, None)
    }

    pub(crate) fn record_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
        runs: i64,
    ) -> RuleResult {
        if !rank_passed(rank) {
            return Ok(());
        }
        let Some((original, _)) = stage.split_once('_') else { return Ok(()) };
        let Some(activity) = Self::for_edition(original) else { return Ok(()) };
        let edition = some_or!(activity.open_edition(state, pkg, started_at, false), return Ok(()));
        ClearRule::Ranked.apply(state, pkg, edition, Some((stage, rank, runs)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::activities) enum ClearRule {
    Ranked,
    LoneTrail,
    Informant,
}

impl ClearRule {
    pub(in crate::activities) fn apply(
        self, state: &mut PlayerState, pkg: &Package, edition: &str, battle: Option<(&str, i64, i64)>,
    ) -> RuleResult {
        let (group, missions) = some_or!(activity_missions(pkg, edition), return Ok(()));
        if self == Self::Ranked && !group_unlocked(state, &group) {
            return Ok(());
        }
        for meta in &missions {
            if let Some((stage, rank, runs)) = battle {
                if matches_clear(meta, stage, rank) && mission_active(state, pkg, meta) {
                    let progress = saved_value(state, meta).max(0).saturating_add(runs);
                    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)?;
                }
            } else if self != Self::LoneTrail {
                refresh_mission(state, pkg, meta)?;
            } else {
                initialize_mission(state, pkg, meta)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let mut progress = saved_value(state, meta);
    // 复刻继承关卡星级，只有首开任务可以用关卡存档回算通关。
    if matches!(
        meta.mission_group.as_str(),
        act35side::ORIGINAL | act38side::ORIGINAL | act46side::ORIGINAL
            | gunsmith::ORIGINAL | crate::act44side::ORIGINAL
    ) && meta.template == "CompleteAnyStage"
    {
        progress = progress.max(stage_progress(state, meta));
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
}
