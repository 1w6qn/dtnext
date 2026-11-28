//! 巡游日程单按内容包的首开与复刻任务组结算。

use super::*;
use crate::act38side::{edition_at, entry_unlocked, stage_belongs, ORIGINAL, RERUN};

pub(super) fn claim_open(state: &mut PlayerState, pkg: &Package, now: i64, edition: &str) -> bool {
    edition_at(pkg, now, true) == Some(edition) && entry_unlocked(state)
}

pub fn refresh_firework_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(edition) = edition_at(pkg, now, true).filter(|_| entry_unlocked(state)) else {
        return Ok(());
    };
    if let Some((group, missions)) = activity_missions(pkg, edition) {
        if group_unlocked(state, &group) {
            for meta in missions {
                refresh_mission(state, pkg, &meta)?;
            }
        }
    }
    Ok(())
}

fn active(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> bool {
    state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED && conditions_met(state, pkg, meta)
}

fn saved_progress(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0))
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if !active(state, pkg, meta) {
        return Ok(false);
    }
    let mut progress = saved_progress(state, meta);
    // 首开单关任务可用关卡星级回算。复刻继承关卡星级，本期任务进度只由本期战斗累积。
    if meta.mission_group == ORIGINAL && meta.template == "CompleteAnyStage" {
        progress = progress.max(evaluate_value(state, pkg, meta));
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), progress)
}

pub(crate) fn record_firework_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if rank < 2 || !stage_belongs(stage) || !entry_unlocked(state) {
        return Ok(());
    }
    let Some(edition) = edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    let Some((group, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in missions {
        let minimum_rank = match (meta.template.as_str(), param_at(&meta, 0)) {
            ("CompleteAnyStage", "0") => param_at(&meta, 2).parse().ok(),
            ("CompleteStageAct", "0") => Some(2),
            ("CompleteStageAct", "1") => param_at(&meta, 3).parse().ok(),
            _ => None,
        };
        if !minimum_rank.is_some_and(|minimum| rank >= minimum)
            || !param_at(&meta, 1).split('^').any(|id| id == stage)
            || !active(state, pkg, &meta)
        {
            continue;
        }
        let progress = saved_progress(state, &meta).saturating_add(1);
        set_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target_of(&meta),
            progress,
        )?;
    }
    Ok(())
}

pub(super) fn rerun_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if reward.item_type == "FURN" {
            rewards.extend(crate::grant::replicate_furniture(
                state, pkg, RERUN, reward,
            )?);
        } else {
            rewards.push(reward.clone());
        }
    }
    Ok(rewards)
}

pub(super) fn confirm_firework_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    edition: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !claim_open(state, pkg, now, edition) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, edition) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(edition, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
