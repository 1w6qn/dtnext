use super::*;
use dtnext_rules_core::prelude::*;
use crate::{act38side, act42side::content as gunsmith, act46side};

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
                .filter(|_| stage_cleared(state, act46side::MAIN_ENTRY)),
        }
    }

    pub(crate) fn refresh(self, state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let Some(edition) = self.open_edition(state, pkg, now, true) else {
            return Ok(());
        };
        refresh_edition(state, pkg, edition)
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
        if rank < 2 || !belongs {
            return Ok(());
        }
        let Some(edition) = self.open_edition(state, pkg, started_at, false) else {
            return Ok(());
        };
        record_clear(state, pkg, edition, stage, rank)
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

pub(super) fn refresh_edition(state: &mut PlayerState, pkg: &Package, edition: &str) -> RuleResult {
    for meta in &unlocked_missions(state, pkg, edition) {
        refresh_mission(state, pkg, meta)?;
    }
    Ok(())
}

pub(super) fn record_clear(
    state: &mut PlayerState,
    pkg: &Package,
    edition: &str,
    stage: &str,
    rank: i64,
) -> RuleResult {
    let lone_trail = act25side::is_edition(edition);
    let missions = if lone_trail {
        let Some((_, missions)) = activity_missions(pkg, edition) else {
            return Ok(());
        };
        missions
    } else {
        unlocked_missions(state, pkg, edition)
    };
    for meta in &missions {
        let required = |index| param_at(meta, index).parse::<i64>().ok().or(lone_trail.then_some(3));
        let minimum = match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") => required(2),
            ("CompleteStageAct", "0") => Some(2),
            ("CompleteStageAct", "1") => required(3),
            _ => None,
        };
        if minimum.is_some_and(|minimum| rank >= minimum)
            && param_at(meta, 1).split('^').any(|id| id == stage)
            && mission_active(state, pkg, meta)
        {
            let progress = saved_progress(state, meta).saturating_add(1);
            set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)?;
        }
    }
    Ok(())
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
