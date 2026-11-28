use super::*;
use crate::act36side::{ID, entered, is_stage, playing, rewarding};

pub(crate) fn refresh_act36side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if rewarding(pkg, now) {
        update_missions(state, pkg, None)?;
    }
    Ok(())
}

pub(crate) fn record_act36side_clear(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if matches!(rank, 2 | 3) && is_stage(stage) && playing(pkg, started_at) {
        update_missions(state, pkg, Some(stage))?;
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    cleared: Option<&str>,
) -> Result<(), RuleError> {
    if !entered(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    if group_unlocked(state, &group) {
        for meta in &missions {
            update_mission(state, pkg, meta, cleared)?;
        }
    }
    Ok(())
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    cleared: Option<&str>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| (*value).max(0));
    let target = target_of(meta);
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        ("CompleteStageAct", "0") => {
            let stage_ids = param_at(meta, 1).split('^');
            let recorded = stage_ids
                .clone()
                .map(|id| stage_complete_times(state, id).max(0))
                .fold(0, i64::saturating_add);
            let increment =
                i64::from(cleared.is_some_and(|stage| stage_ids.clone().any(|id| id == stage)));
            saved.saturating_add(increment).max(recorded)
        }
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(super) fn confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, claim, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
