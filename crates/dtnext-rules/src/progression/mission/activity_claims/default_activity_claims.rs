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
    let playing = event::playing(package, now);
    for meta in requested_missions(event::ID, claim, &group, &missions, DuplicateIds::Skip) {
        out.changed |= act9d0::update_mission(&mut next, package, meta, playing, None)?;
        confirm_loaded_activity_mission(&mut next, package, now, meta, &group, &mut out)?;
    }
    *state = next;
    Ok(out)
}
