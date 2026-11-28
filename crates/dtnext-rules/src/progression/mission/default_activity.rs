use super::*;
use crate::default_activity as event;

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if event::rewarding(package, now) && event::entered(state) {
        update_group(state, package, event::playing(package, now), None)?;
    }
    Ok(())
}

pub(crate) fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    battle: &BattleMissionCtx,
) -> Result<(), RuleError> {
    if matches!(battle.complete_state, 2 | 3) && !battle.is_practice {
        update_group(state, package, true, Some(battle))?;
    }
    Ok(())
}

fn update_group(
    state: &mut PlayerState,
    package: &Package,
    playing: bool,
    battle: Option<&BattleMissionCtx>,
) -> Result<(), RuleError> {
    let Some((group, missions)) = activity_missions(package, event::ID) else {
        return Ok(());
    };
    if group_unlocked(state, &group) {
        for meta in &missions {
            act9d0::update_mission(state, package, meta, playing, battle)?;
        }
    }
    Ok(())
}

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
            out.changed |= act9d0::update_mission(
                &mut next, package, meta, event::playing(package, now), None,
            )?;
            confirm_loaded_activity_mission(&mut next, package, now, meta, &group, &mut out, true)?;
        }
    }
    *state = next;
    Ok(out)
}

pub(super) fn rewards(meta: &MissionDef) -> Vec<RewardBundle> {
    let mut rewards = meta.rewards.clone();
    for reward in &mut rewards {
        if reward.id == event::ID {
            reward.item_type = "ACTIVITY_COIN".to_owned();
        } else if reward.item_type == "NONE" && reward.id.starts_with("furni_") {
            reward.item_type = "FURN".to_owned();
        }
    }
    rewards
}
