use super::super::*;
use crate::multiplay_v3::missions;

pub(in super::super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> RuleResult {
    let id = meta.mission_group.as_str();
    let Some(changed) = missions::prepare_claim(state, pkg, now, meta, group)? else {
        return Ok(());
    };
    out.changed |= changed;
    if !claimable_progress(state, pkg, meta) {
        return Ok(());
    }
    grant_mission_rewards(state, pkg, now, &meta.rewards, out, ACTIVITY_MISSION_TYPE)?;
    missions::unlock_title(state, pkg, id, &meta.id)?;
    mark_claimed(state, &meta.ty, &meta.id)?;
    complete_rewardless_activity_group(state, id, group)?;
    let medals = crate::multiplay_v3::settle_medals(state, pkg, now, id, None)?;
    crate::system_push::enqueue_medals(state, medals)?;
    out.changed = true;
    Ok(())
}
