//! 「揭幕者们」与「雪山降临1101」首开、复刻的关卡通关任务。

use super::{
    activity_missions, activity_reward_window_open, conditions_met, group_unlocked, param_at, saved_value,
    set_node, stage_progress, stage_state, state_of, target_of, GroupDef, MissionDef, MISSION_STATE_ACTIVE,
    MISSION_STATE_CLAIMED,
};
use crate::{act38side, act46side, RuleError};
use dtnext_data::Package;
use dtnext_state::PlayerState;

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
        match self {
            Self::Firework => {
                act38side::edition_at(pkg, now, include_reward).filter(|_| act38side::entry_unlocked(state))
            }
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
            let progress = saved_value(state, &meta).max(0).saturating_add(1);
            set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), progress)?;
        }
        Ok(())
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

fn active(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED && conditions_met(state, pkg, meta)
}

pub(crate) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if !active(state, pkg, meta) {
        return Ok(false);
    }
    let mut progress = saved_value(state, meta).max(0);
    // 复刻继承关卡星级，只有首开任务可以用关卡存档回算通关。
    if matches!(
        meta.mission_group.as_str(),
        act38side::ORIGINAL | act46side::ORIGINAL
    ) && meta.template == "CompleteAnyStage"
    {
        progress = progress.max(stage_progress(state, meta));
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
}

pub fn refresh_firework_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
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
