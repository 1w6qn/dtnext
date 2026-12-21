use dtnext_rules_core::prelude::*;
use super::*;
use crate::default_activity as event;

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if event::rewarding(package, now) && event::entered(state) {
        update_group(state, package, event::playing(package, now), None)?;
    }
    Ok(())
}

pub(crate) fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    battle: &BattleMissionCtx,
) -> RuleResult {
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
) -> RuleResult {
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

pub(crate) fn rewards(meta: &MissionDef) -> Vec<RewardBundle> {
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
