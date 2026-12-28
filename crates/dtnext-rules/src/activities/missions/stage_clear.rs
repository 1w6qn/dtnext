use super::*;
use dtnext_rules_core::prelude::*;
use crate::{act38side, act42side::content as gunsmith, act46side};

pub(in crate::activities) fn stage_matches(meta: &MissionDef, stage: &str) -> bool {
    param_at(meta, 1).split('^').any(|id| id == stage)
}

pub(in crate::activities) fn meets_rank(meta: &MissionDef, rank: i64, fallback: Option<i64>) -> bool {
    let index = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => 2,
        ("CompleteStageAct", "0") => return rank_passed(rank),
        ("CompleteStageAct", "1") => 3,
        _ => return false,
    };
    param_at(meta, index).parse::<i64>().ok().or(fallback).is_some_and(|min| rank >= min)
}

pub(in crate::activities) fn matches_clear(
    meta: &MissionDef, stage: &str, rank: i64, fallback: Option<i64>,
) -> bool {
    meets_rank(meta, rank, fallback) && stage_matches(meta, stage)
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
    Firework,
    Rebuild,
}

impl StageMissionActivity {
    pub(crate) fn for_edition(edition: &str) -> Option<Self> {
        match edition {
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
        self,
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
    ) -> RuleResult {
        let belongs = match self {
            Self::Firework => act38side::stage_belongs(stage),
            Self::Rebuild => act46side::stage_belongs(stage),
        };
        if !rank_passed(rank) || !belongs {
            return Ok(());
        }
        let edition = some_or!(self.open_edition(state, pkg, started_at, false), return Ok(()));
        ClearRule::Ranked.apply(state, pkg, edition, Some((stage, rank)))
    }

    pub(crate) fn can_refresh_for_claim(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
    ) -> bool {
        self.open_edition(state, pkg, now, true) == Some(meta.mission_group.as_str())
            && (self != Self::Firework || activity_reward_window_open(state, pkg, now, meta, group))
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
        self, state: &mut PlayerState, pkg: &Package, edition: &str, battle: Option<(&str, i64)>,
    ) -> RuleResult {
        let (group, missions) = some_or!(activity_missions(pkg, edition), return Ok(()));
        if self == Self::Ranked && !group_unlocked(state, &group) {
            return Ok(());
        }
        for meta in &missions {
            if let Some((stage, rank)) = battle {
                self.record(state, pkg, meta, stage, rank)?;
            } else if self != Self::LoneTrail {
                refresh_mission(state, pkg, meta)?;
            } else {
                initialize_mission(state, pkg, meta)?;
            }
        }
        Ok(())
    }

    fn record(self, state: &mut PlayerState, pkg: &Package, meta: &MissionDef, stage: &str, rank: i64) -> RuleResult {
        let fallback = match self {
            Self::Ranked => None,
            Self::LoneTrail => Some(3),
            Self::Informant => Some(2),
        };
        if !matches_clear(meta, stage, rank, fallback) || !mission_active(state, pkg, meta) {
            return Ok(());
        }
        if self == Self::Informant {
            let saved = saved_value(state, meta).max(0);
            let value = if meta.template == "CompleteAnyStage" { saved.max(1) } else { saved.saturating_add(1) };
            write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)?;
        } else {
            let progress = saved_progress(state, meta).saturating_add(1);
            set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)?;
        }
        Ok(())
    }
}

fn saved_progress(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let value = saved_value(state, meta);
    match meta.mission_group.as_str() {
        gunsmith::ORIGINAL | gunsmith::RERUN => value,
        id if act25side::is_edition(id) => value,
        _ => value.max(0),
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
    let mut progress = saved_progress(state, meta);
    // 复刻继承关卡星级，只有首开任务可以用关卡存档回算通关。
    if matches!(
        meta.mission_group.as_str(),
        act38side::ORIGINAL | act46side::ORIGINAL | gunsmith::ORIGINAL | crate::act44side::ORIGINAL
    ) && meta.template == "CompleteAnyStage"
    {
        progress = progress.max(stage_progress(state, meta));
    }
    let id = meta.mission_group.as_str();
    if StageMissionActivity::for_edition(id).is_some() || matches!(id, gunsmith::ORIGINAL | gunsmith::RERUN) {
        set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
    } else {
        // 相谈室按内容表选期次，保留本期累计次数。
        write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
    }
}
