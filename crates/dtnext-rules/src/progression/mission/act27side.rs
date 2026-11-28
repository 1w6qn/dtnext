use super::*;
use crate::act27side::event;

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for id in activity_claim_ids(id, claim, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(crate) fn refresh_act27side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if event::edition(pkg, now, true) != Some(id) || !event::entered(state) {
        return Ok(());
    }
    if let Some((group, missions)) = activity_missions(pkg, id) {
        for meta in &missions {
            if activity_reward_window_open(state, pkg, now, meta, &group) {
                update(state, pkg, meta, None)?;
            }
        }
    }
    Ok(())
}

pub(crate) struct Act27sideBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
}

pub(crate) fn record_act27side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    battle: &Act27sideBattle<'_>,
) -> Result<(), RuleError> {
    if let Some((group, missions)) = activity_missions(pkg, id) {
        if group_unlocked(state, &group) {
            for meta in &missions {
                update(state, pkg, meta, Some(battle))?;
            }
        }
    }
    Ok(())
}

pub(super) fn update(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&Act27sideBattle<'_>>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| *value);
    let param = |index| param_at(meta, index);
    let (target, value) = match (meta.template.as_str(), param(0)) {
        ("CompleteAnyStage", "0") => (1, saved.max(evaluate_value(state, pkg, meta))),
        ("CompleteStageAct", "0" | "1") => {
            let rank = if param(0) == "0" {
                2
            } else {
                int_or(param(3), 2)
            };
            let passed = battle.is_some_and(|battle| {
                battle.rank >= rank && param(1).split('^').any(|stage| stage == battle.stage)
            });
            (target_of(meta), saved.saturating_add(i64::from(passed)))
        }
        ("CompleteStageCondition", "8") => {
            let reached = battle.is_some_and(|battle| {
                let need = int_or(param(5), 0);
                battle.stage == param(2)
                    && battle.rank >= int_or(param(1), 2)
                    && need > 0
                    && activity_battle_event_count(
                        battle.extra_info,
                        battle.enemy_stats,
                        param(3),
                        param(4),
                    ) >= need
            });
            (1, saved.max(i64::from(reached)))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}
