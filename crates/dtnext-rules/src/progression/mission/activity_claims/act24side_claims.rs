use super::*;
use crate::activities::missions::act24side::is_edition;

pub(super) fn confirm_act24side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !is_edition(activity_id) || !crate::act24side::entered(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let ids = match claim {
        ActivityClaim::Single(id) => {
            if group.mission_ids.iter().any(|member| member == id) {
                confirm_data_only_mission(state, pkg, now, id, &mut out, true)?;
            }
            return Ok(out);
        }
        ActivityClaim::List(ids) => ids,
        ActivityClaim::Group(id) if id == activity_id => &group.mission_ids,
        ActivityClaim::Group(_) => return Ok(out),
    };
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        confirm_data_only_mission(state, pkg, now, id, &mut out, true)?;
    }
    Ok(out)
}
