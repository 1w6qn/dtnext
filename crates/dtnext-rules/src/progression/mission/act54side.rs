use super::*;
use crate::act54side::{ID, entered, rewarding};

pub(crate) fn refresh_act54side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(());
    }
    if let Some((group, missions)) = activity_missions(pkg, ID) {
        if group_unlocked(state, &group) {
            for meta in missions {
                refresh_mission(state, pkg, &meta)?;
            }
        }
    }
    Ok(())
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => evaluate_value(state, pkg, meta),
        // 月行水上只开放一期，关卡通关次数已排除演习和失败。
        ("CompleteStageAct", "0") => param_at(meta, 1)
            .split('^')
            .map(|stage| stage_complete_times(state, stage))
            .fold(0_i64, i64::saturating_add),
        _ => return Ok(false),
    };
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    let target = target_of(meta);
    set_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target,
        saved.max(value).min(target),
    )
}

pub(super) fn confirm(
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
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
