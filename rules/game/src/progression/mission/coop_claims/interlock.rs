use super::super::*;
use crate::multiplayer::interlock::{missions_open, refresh_mission_nodes, ID};

pub(in super::super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    if !missions_open(state, package, now) || matches!(request, ActivityClaim::Group(_)) {
        return Ok(out);
    }
    let (group, missions) = activity_missions(package, ID).or_internal("联锁竞赛缺少任务配置")?;
    refresh_mission_nodes(state, &missions)?;
    for meta in requested_missions(ID, request, &group, &missions) {
        if !claimable_progress(state, package, meta) {
            continue;
        }
        grant_mission_rewards(state, package, now, &meta.rewards, &mut out, ACTIVITY_MISSION_TYPE)?;
        common::mark_progress_claimed(state, meta, MissionProgress { target: 1, value: 1 })?;
        out.changed = true;
    }
    complete_rewardless_activity_group(state, ID, &group)?;
    Ok(out)
}
