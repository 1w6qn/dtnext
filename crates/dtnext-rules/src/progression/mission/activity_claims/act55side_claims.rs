use super::*;
use crate::act55side::{entered, rewarding, ID};
use crate::activities::missions::act55side::refresh_mission;

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group) {
        return Ok(out);
    }
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            out.changed |= refresh_mission(state, pkg, meta)?;
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    if !out.reward_items.is_empty() {
        crate::medal_progress::settle_act55side_mission_medals(state, pkg, now)?;
    }
    Ok(out)
}
