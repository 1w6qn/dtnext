use dtnext_rules_core::prelude::*;
use super::*;
use crate::act29side::{active_id, daily_completed, ORIGINAL, RERUN};

const DAILY: &str = "Act29SideCompleteDailyInvest";

pub(crate) fn act29side_reward_edition(pkg: &Package, now: i64) -> Option<&'static str> {
    crate::activities::shared::window::edition_at(pkg, now, true, [ORIGINAL, RERUN])
}

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

fn unlocked(state: &mut PlayerState) -> bool {
    stage_cleared(state, "main_01-10")
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> bool {
    act29side_reward_edition(pkg, now) == Some(id) && unlocked(state)
}

pub(crate) fn refresh_act29side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> RuleResult {
    let id = some_or!(act29side_reward_edition(pkg, now), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    let (group, missions) = some_or!(activity_missions(pkg, id), return Ok(()));
    for meta in &missions {
        refresh_claim(state, pkg, now, meta, &group)?;
    }
    ensure_group_marker(state, id)?;
    complete_rewardless_activity_group(state, id, &group)
}

pub(crate) fn refresh_claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> RuleResult<bool> {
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
                saved_value(state, &meta).max(0)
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
) -> RuleResult {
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
) -> RuleResult {
    if rank < 2 || !unlocked(state) {
        return Ok(());
    }
    let id = some_or!(active_id(pkg, started_at), return Ok(()));
    for meta in &unlocked_missions(state, pkg, id) {
        if meta.count_end_ts < 0 || started_at <= meta.count_end_ts {
            update(state, pkg, meta, Some((stage, rank, extra_info)))?;
        }
    }
    Ok(())
}

fn update(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<(&str, i64, &Value)>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let param = |index| param_at(meta, index);
    let saved = saved_value(state, meta).max(0);
    let (target, value) = match (meta.template.as_str(), param(0)) {
        (DAILY, "0") => (
            int_or(param(1), 0),
            saved.max(daily_completed(state, &meta.mission_group)),
        ),
        ("CompleteAnyStage" | "CompleteStageAct", _) => {
            let clear = battle.map(|(stage, rank, _)| (stage, rank));
            let value = some_or!(stage_records::edition_progress(state, meta, saved, clear), return Ok(false));
            let target = if meta.template == "CompleteAnyStage" { 1 } else { target_of(meta) };
            (target, value)
        }
        ("CompleteStageCondition", "8" | "10" | "11") => {
            let reached = battle.is_some_and(|(stage, rank, info)| {
                param(2).split('^').any(|id| id == stage)
                    && param(1).parse::<i64>().is_ok_and(|gate| rank >= gate)
                    && activity_stage_condition(meta, info)
            });
            (1, saved.max(i64::from(reached)))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}
