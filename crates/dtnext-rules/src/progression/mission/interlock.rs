use super::*;
use crate::multiplayer::interlock::{missions_open, refresh_mission_nodes, ID};

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !missions_open(state, package, now) || matches!(request, ActivityClaim::Group(_)) {
        return Ok(out);
    }
    let (group, missions) = activity_missions(package, ID)
        .ok_or_else(|| RuleError::internal("联锁竞赛缺少任务配置"))?;
    refresh_mission_nodes(state, &missions)?;
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, request, &group, &mut one) {
        let Some(meta) = missions.iter().find(|mission| mission.id == *id) else {
            continue;
        };
        if state_of(state, ACTIVITY_MISSION_TYPE, id) != MISSION_STATE_ACTIVE
            || !progress_full(state, meta)
            || !conditions_met(state, package, meta)
        {
            continue;
        }
        grant_mission_rewards(
            state,
            package,
            now,
            &meta.rewards,
            &mut out,
            ACTIVITY_MISSION_TYPE,
            true,
        )?;
        write_node(state, meta, MISSION_STATE_CLAIMED, 1, 1)?;
        out.changed = true;
    }
    complete_rewardless_activity_group(state, ID, &group)?;
    Ok(out)
}
