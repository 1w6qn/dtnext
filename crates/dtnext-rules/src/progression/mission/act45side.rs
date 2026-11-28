use super::*;
use crate::act45side::{active, entered, stage_belongs, ID};

pub fn refresh_act45side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !active(pkg, now, true) || !entered(state) {
        return Ok(());
    }
    if let Some((group, missions)) = activity_missions(pkg, ID) {
        if group_unlocked(state, &group) {
            for meta in &missions {
                update(state, pkg, meta)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn record_act45side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if matches!(rank, 2 | 3) && stage_belongs(stage) && active(pkg, started_at, false) {
        refresh_act45side_missions(state, pkg, started_at)?;
    }
    Ok(())
}

pub(super) fn update(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let target = target_of(meta);
    if target <= 0 {
        return Ok(false);
    }
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => evaluate_value(state, pkg, meta),
        // 活动只有一期，任务关卡清单中的成功场次可从关卡存档重建。
        ("CompleteStageAct", "0") => param_at(meta, 1)
            .split('^')
            .filter_map(|stage| {
                (stage_state(state, stage) >= 2).then(|| stage_complete_times(state, stage).max(0))
            })
            .fold(0_i64, i64::saturating_add),
        _ => return Ok(false),
    };
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value.max(saved))
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !active(pkg, now, true) || !entered(state) {
        return Ok(out);
    }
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
