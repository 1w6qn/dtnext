use super::*;
use crate::act29side::{active_id, daily_completed, ORIGINAL, RERUN};

const DAILY: &str = "Act29SideCompleteDailyInvest";

pub(crate) fn act29side_reward_edition(pkg: &Package, now: i64) -> Option<&'static str> {
    [ORIGINAL, RERUN].into_iter().find(|id| {
        pkg.record(ACTIVITY_TABLE, "BasicInfo", id)
            .is_some_and(|activity| {
                matches!((activity.i64("StartTime"), activity.i64("RewardEndTime")),
                    (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
            })
    })
}

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

fn unlocked(state: &mut PlayerState) -> bool {
    stage_state(state, "main_01-10") >= 2
}

pub(super) fn confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if act29side_reward_edition(pkg, now) != Some(id) || !unlocked(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(id, claim, &group, &mut one);
    let mut seen = HashSet::new();
    for mission_id in ids.iter().filter(|id| seen.insert(*id)) {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == mission_id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(super) fn claim_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut out = Vec::new();
    for reward in &meta.rewards {
        if matches!(
            reward.id.as_str(),
            "act29side_token_erin" | "act29side_token_erin_rep_1"
        ) {
            out.push(RewardBundle::new(&reward.id, reward.count, "ACTIVITY_ITEM"));
        } else if meta.mission_group == RERUN && reward.item_type == "FURN" {
            out.extend(crate::grant::replicate_furniture(
                state, pkg, RERUN, reward,
            )?);
        } else {
            out.push(reward.clone());
        }
    }
    Ok(out)
}

pub(crate) fn refresh_act29side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(id) = act29side_reward_edition(pkg, now) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    for meta in &missions {
        refresh_claim(state, pkg, now, meta, &group)?;
    }
    if !state.contains(&["mission", "missionGroups", id]) {
        state.set_i64(&["mission", "missionGroups", id], 0)?;
    }
    complete_rewardless_activity_group(state, id, &group)
}

pub(super) fn refresh_claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> Result<bool, RuleError> {
    if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(false);
    }
    update(state, pkg, meta, None)
}

pub(crate) fn saved_tuning_completions(state: &mut PlayerState, pkg: &Package, id: &str) -> i64 {
    activity_missions(pkg, id)
        .into_iter()
        .flat_map(|(_, missions)| missions)
        .filter(|meta| meta.template == DAILY)
        .map(|meta| {
            if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED {
                int_or(param_at(&meta, 1), 0)
            } else {
                saved(state, &meta)
            }
        })
        .max()
        .unwrap_or(0)
}

pub(crate) fn refresh_tuning_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<(), RuleError> {
    if let Some((group, missions)) = activity_missions(pkg, id) {
        for meta in missions.iter().filter(|meta| meta.template == DAILY) {
            refresh_claim(state, pkg, now, meta, &group)?;
        }
    }
    Ok(())
}

pub(crate) fn record_act29side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
    extra_info: &Value,
) -> Result<(), RuleError> {
    if rank < 2 || !unlocked(state) {
        return Ok(());
    }
    let Some(id) = active_id(pkg, started_at) else {
        return Ok(());
    };
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    if group_unlocked(state, &group) {
        for meta in &missions {
            if meta.count_end_ts < 0 || started_at <= meta.count_end_ts {
                update(state, pkg, meta, Some((stage, rank, extra_info)))?;
            }
        }
    }
    Ok(())
}

fn saved(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0))
}

fn update(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<(&str, i64, &Value)>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let param = |index| param_at(meta, index);
    let saved = saved(state, meta);
    let passes = |stage, rank| {
        battle.is_some_and(|(id, result, _)| {
            param(stage).split('^').any(|s| s == id)
                && param(rank).parse::<i64>().is_ok_and(|gate| result >= gate)
        })
    };
    let (target, value) = match (meta.template.as_str(), param(0)) {
        (DAILY, "0") => (
            int_or(param(1), 0),
            saved.max(daily_completed(state, &meta.mission_group)),
        ),
        ("CompleteAnyStage", "0") => (1, saved.max(evaluate_value(state, pkg, meta))),
        ("CompleteStageAct", "0") => {
            let cleared =
                battle.is_some_and(|(stage, _, _)| param(1).split('^').any(|s| s == stage));
            (target_of(meta), saved.saturating_add(i64::from(cleared)))
        }
        ("CompleteStageAct", "1") => (target_of(meta), saved.max(i64::from(passes(1, 3)))),
        ("CompleteStageCondition", "8" | "10" | "11") => {
            let reached = battle
                .is_some_and(|(_, _, info)| passes(2, 1) && activity_stage_condition(meta, info));
            (1, saved.max(i64::from(reached)))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}
