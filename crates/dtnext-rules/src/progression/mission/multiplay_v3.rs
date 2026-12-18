use std::collections::BTreeSet;

use super::*;
use crate::multiplay_v3::missions;

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = BTreeSet::new();
    for id in activity_claim_ids(activity_id, claim, &group, &mut one) {
        if seen.insert(id) {
            if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
                confirm_mission(state, pkg, now, meta, &group, &mut out, true)?;
            }
        }
    }
    Ok(out)
}

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    let id = meta.mission_group.as_str();
    let Some(changed) = missions::prepare_claim(state, pkg, now, meta, group)? else {
        return Ok(());
    };
    out.changed |= changed;
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    grant_mission_rewards(
        state,
        pkg,
        now,
        &meta.rewards,
        out,
        ACTIVITY_MISSION_TYPE,
        v2,
    )?;
    missions::unlock_title(state, pkg, id, &meta.id)?;
    mark_claimed(state, &meta.ty, &meta.id)?;
    complete_rewardless_activity_group(state, id, group)?;
    let medals = crate::multiplay_v3::settle_medals(state, pkg, now, id, None)?;
    crate::system_push::enqueue_medals(state, medals)?;
    out.changed = true;
    Ok(())
}
