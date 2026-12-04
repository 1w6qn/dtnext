//! 「揭幕者们」与「雪山降临1101」首开、复刻的关卡通关任务。

use super::{
    activity_claim_ids, activity_missions, activity_reward_window_open, conditions_met,
    confirm_loaded_activity_mission, evaluate_value, group_unlocked, param_at, progress_of,
    set_node, stage_state, state_of, target_of, ActivityClaim, GroupDef, MissionDef,
    MissionOutcome, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use crate::{act38side, act46side, medal_progress, RuleError};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StageMissionActivity {
    Firework,
    Rebuild,
}

impl StageMissionActivity {
    pub(super) fn for_edition(edition: &str) -> Option<Self> {
        match edition {
            act38side::ORIGINAL | act38side::RERUN => Some(Self::Firework),
            act46side::ORIGINAL | act46side::RERUN => Some(Self::Rebuild),
            _ => None,
        }
    }

    fn open_edition(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        include_reward: bool,
    ) -> Option<&'static str> {
        match self {
            Self::Firework => act38side::edition_at(pkg, now, include_reward)
                .filter(|_| act38side::entry_unlocked(state)),
            Self::Rebuild => act46side::edition_at(pkg, now, include_reward)
                .filter(|_| stage_state(state, act46side::MAIN_ENTRY) >= 2),
        }
    }

    fn refresh(self, state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
        let Some(edition) = self.open_edition(state, pkg, now, true) else {
            return Ok(());
        };
        let Some((group, missions)) = activity_missions(pkg, edition) else {
            return Ok(());
        };
        if group_unlocked(state, &group) {
            for meta in missions {
                refresh_mission(state, pkg, &meta)?;
            }
        }
        Ok(())
    }

    fn record_battle(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
    ) -> Result<(), RuleError> {
        let belongs = match self {
            Self::Firework => act38side::stage_belongs(stage),
            Self::Rebuild => act46side::stage_belongs(stage),
        };
        if rank < 2 || !belongs {
            return Ok(());
        }
        let Some(edition) = self.open_edition(state, pkg, started_at, false) else {
            return Ok(());
        };
        let Some((group, missions)) = activity_missions(pkg, edition) else {
            return Ok(());
        };
        if !group_unlocked(state, &group) {
            return Ok(());
        }
        for meta in missions {
            let minimum_rank = match (meta.template.as_str(), param_at(&meta, 0)) {
                ("CompleteAnyStage", "0") => param_at(&meta, 2).parse().ok(),
                ("CompleteStageAct", "0") => Some(2),
                ("CompleteStageAct", "1") => param_at(&meta, 3).parse().ok(),
                _ => None,
            };
            if !minimum_rank.is_some_and(|minimum| rank >= minimum)
                || !param_at(&meta, 1).split('^').any(|id| id == stage)
                || !active(state, pkg, &meta)
            {
                continue;
            }
            let progress = saved_progress(state, &meta).saturating_add(1);
            set_node(
                state,
                &meta,
                MISSION_STATE_ACTIVE,
                target_of(&meta),
                progress,
            )?;
        }
        Ok(())
    }

    pub(super) fn confirm(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        edition: &str,
        claim: ActivityClaim<'_>,
    ) -> Result<MissionOutcome, RuleError> {
        let mut out = MissionOutcome::default();
        if self.open_edition(state, pkg, now, true) != Some(edition) {
            return Ok(out);
        }
        let Some((group, missions)) = activity_missions(pkg, edition) else {
            return Ok(out);
        };
        let mut one = [String::new()];
        let mut seen = HashSet::new();
        for id in activity_claim_ids(edition, claim, &group, &mut one)
            .iter()
            .filter(|id| seen.insert(*id))
        {
            if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
                confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
            }
        }
        Ok(out)
    }

    pub(super) fn can_refresh_for_claim(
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

    pub(super) fn settle_medals(
        self,
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> Result<(), RuleError> {
        match self {
            Self::Firework => medal_progress::settle_firework_medals(state, pkg, now),
            Self::Rebuild => medal_progress::settle_act46side_mission_medals(state, pkg, now),
        }
    }
}

fn active(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED && conditions_met(state, pkg, meta)
}

fn saved_progress(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0))
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if !active(state, pkg, meta) {
        return Ok(false);
    }
    let mut progress = saved_progress(state, meta);
    // 复刻继承关卡星级，只有首开任务可以用关卡存档回算通关。
    if matches!(
        meta.mission_group.as_str(),
        act38side::ORIGINAL | act46side::ORIGINAL
    ) && meta.template == "CompleteAnyStage"
    {
        progress = progress.max(evaluate_value(state, pkg, meta));
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
}

pub fn refresh_firework_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    StageMissionActivity::Firework.refresh(state, pkg, now)
}

pub(crate) fn refresh_act46side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    StageMissionActivity::Rebuild.refresh(state, pkg, now)
}

pub(crate) fn record_firework_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    StageMissionActivity::Firework.record_battle(state, pkg, started_at, stage, rank)
}

pub(crate) fn record_act46side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    StageMissionActivity::Rebuild.record_battle(state, pkg, started_at, stage, rank)
}
