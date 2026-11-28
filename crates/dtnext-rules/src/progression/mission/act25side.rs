use super::*;
use crate::act25side::content::{self, ENTRY_STAGE, ORIGINAL, RERUN};

pub fn refresh_lone_trail(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(edition) = content::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !content::stage_clear(state, ENTRY_STAGE) {
        return Ok(());
    }
    if let Some((_, missions)) = activity_missions(pkg, edition) {
        for meta in missions {
            if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == 0
                && conditions_met(state, pkg, &meta)
            {
                set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), 0)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn record_lone_trail_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if !content::stage_belongs(stage) || rank < 2 {
        return Ok(());
    }
    let Some(edition) = content::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    let Some((_, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    for meta in missions {
        let required_rank = match (meta.template.as_str(), param_at(&meta, 0)) {
            ("CompleteAnyStage", "0") => int_or(param_at(&meta, 2), 3),
            ("CompleteStageAct", "0") => 2,
            ("CompleteStageAct", "1") => int_or(param_at(&meta, 3), 3),
            _ => continue,
        };
        if rank < required_rank
            || !param_at(&meta, 1).split('^').any(|id| id == stage)
            || state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let previous = progress_of(state, &meta)
            .first()
            .map_or(0, |&(_, value)| value);
        set_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target_of(&meta),
            previous.saturating_add(1),
        )?;
    }
    Ok(())
}

pub(super) fn claim_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    if meta.rewards.is_empty() {
        return Err(RuleError::internal("孤星指令目录缺少奖励定义"));
    }
    let mut result = Vec::new();
    for reward in &meta.rewards {
        // 活动任务沿用历史类型编号，依据两个发行版本的同项奖励还原实际类型。
        let item_type = match reward.id.as_str() {
            "act25side_token_fdrchips" | "act25side_token_fdrchips_rep_1" => "ACTIVITY_ITEM",
            "char_1031_slent2" => "CHAR",
            "mod_unlock_token" => "MATERIAL",
            id if id.starts_with("furni_") => "FURN",
            _ => return Err(RuleError::internal("孤星指令目录奖励类型无效")),
        };
        let reward = RewardBundle::new(&reward.id, reward.count, item_type);
        if meta.mission_group == RERUN && item_type == "FURN" {
            result.extend(crate::template_shop::act25side::replicate_furniture(
                state, pkg, &reward,
            )?);
        } else {
            result.push(reward);
        }
    }
    Ok(result)
}

pub(super) fn confirm_lone_trail_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if content::edition_at(pkg, now, true) != Some(activity_id)
        || !content::stage_clear(state, ENTRY_STAGE)
    {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = HashSet::new();
    for id in activity_claim_ids(activity_id, claim, &group, &mut one)
        .iter()
        .filter(|id| seen.insert(*id))
    {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}
