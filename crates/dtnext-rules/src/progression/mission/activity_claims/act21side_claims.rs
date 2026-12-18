use super::*;
use crate::activities::missions::act21side::unlocked;

pub(super) fn confirm_siracusano_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if crate::act21side::edition_at(pkg, now, true) != Some(activity_id) || !unlocked(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(activity_id, claim, &group, &mut one);
    let definitions: HashMap<_, _> = activity_definitions(pkg, activity_id, true)
        .map(|meta| (meta.id.clone(), meta))
        .collect();
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        if let Some(meta) = definitions.get(id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
