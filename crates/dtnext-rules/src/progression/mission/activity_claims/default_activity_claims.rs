use super::*;
use crate::default_activity as event;

pub(super) fn confirm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !event::rewarding(package, now) || !event::entered(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(package, event::ID) else {
        return Ok(out);
    };
    let mut next = state.fork();
    event::refresh(&mut next, package, now)?;
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(event::ID, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            out.changed |=
                act9d0::update_mission(&mut next, package, meta, event::playing(package, now), None)?;
            confirm_loaded_activity_mission(&mut next, package, now, meta, &group, &mut out, true)?;
        }
    }
    *state = next;
    Ok(out)
}
