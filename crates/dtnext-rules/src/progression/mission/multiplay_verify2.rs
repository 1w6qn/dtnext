use super::*;
use crate::multiplay_verify2::{FAMILY, ID, entered, reward_open, stage_score};

const STAGE_SCORE: &str = "ActMultiplayVerify2PassStageWithScore";

pub(super) fn available(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    reward_open(pkg, now) && state.contains(&["activity", FAMILY, ID]) && entered(state)
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Option<bool>, RuleError> {
    let stage_id = param_at(meta, 2);
    let Ok(target) = param_at(meta, 1).parse::<i64>() else {
        return Ok(None);
    };
    if meta.template != STAGE_SCORE
        || param_at(meta, 0) != "0"
        || target <= 0
        || stage_id.is_empty()
        || state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(None);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    let value = stage_score(state, stage_id).max(saved);
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value).map(Some)
}

pub(crate) fn refresh_multiplay_verify2_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !available(state, pkg, now) {
        return Ok(());
    }
    if let Some((group, missions)) = activity_missions(pkg, ID) {
        if group_unlocked(state, &group) {
            for meta in &missions {
                update_mission(state, pkg, meta)?;
            }
        }
    }
    Ok(())
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !available(state, pkg, now) {
        return Ok(out);
    }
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

pub(crate) fn multiplay_verify2_medal_progress(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    params: &[String],
) -> Option<(i64, i64)> {
    if params.first()?.as_str() != ID || !available(state, pkg, now) {
        return None;
    }
    let target = |index: usize| params.get(index)?.parse::<i64>().ok().filter(|&n| n > 0);
    let stages = || {
        params
            .get(1)
            .map(|ids| ids.split(';').filter(|id| !id.is_empty()))
    };
    Some(match template {
        STAGE_SCORE => {
            let minimum = target(3)?;
            let count = stages()?
                .filter(|stage| stage_score(state, stage) >= minimum)
                .count() as i64;
            (count, target(2)?)
        }
        "ActMultiplayVerify2StageTotalScore" => {
            let total = stages()?.map(|stage| stage_score(state, stage).min(3)).sum();
            (total, target(2)?)
        }
        crate::act44side::MEDAL_TEMPLATE => (
            state
                .get_i64(&["activity", FAMILY, ID, "milestone", "point"])
                .unwrap_or(0),
            target(1)?,
        ),
        _ => return None,
    })
}
