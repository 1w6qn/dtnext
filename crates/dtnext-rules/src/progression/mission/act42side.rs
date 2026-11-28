use super::*;
use crate::act42side::content::{self, ORIGINAL, RERUN};
use crate::act42side::economy::{ORIGINAL_COIN, RERUN_COIN};

fn unlocked(state: &mut PlayerState) -> bool {
    stage_state(state, "main_01-10") >= 2
}

pub(super) fn claim_open(state: &mut PlayerState, pkg: &Package, now: i64, edition: &str) -> bool {
    content::edition_at(pkg, now, true) == Some(edition) && unlocked(state)
}

pub(crate) fn refresh_gunsmith_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(edition) = content::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    if let Some((group, missions)) = activity_missions(pkg, edition) {
        if group_unlocked(state, &group) {
            for meta in missions {
                refresh_mission(state, pkg, &meta)?;
            }
        }
    }
    Ok(())
}

pub(super) fn refresh_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    // 首开的指定关卡任务读共享通关等级。复刻及累计通关任务只读本期战斗写入的进度。
    let value = if meta.mission_group == ORIGINAL && meta.template == "CompleteAnyStage" {
        saved.max(evaluate_value(state, pkg, meta))
    } else {
        saved
    };
    set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
}

pub(crate) fn record_gunsmith_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if !crate::act42side::stage_belongs(stage) || !matches!(rank, 2 | 3) || !unlocked(state) {
        return Ok(());
    }
    let Some(edition) = content::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    let Some((group, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    for meta in missions {
        let required_rank = match (meta.template.as_str(), param_at(&meta, 0)) {
            ("CompleteAnyStage", "0") => param_at(&meta, 2).parse().ok(),
            ("CompleteStageAct", "0") => Some(2),
            ("CompleteStageAct", "1") => param_at(&meta, 3).parse().ok(),
            _ => None,
        };
        if !required_rank.is_some_and(|required| rank >= required)
            || !param_at(&meta, 1)
                .split('^')
                .any(|stage_id| stage_id == stage)
            || state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
            || !conditions_met(state, pkg, &meta)
        {
            continue;
        }
        let saved = progress_of(state, &meta)
            .first()
            .map_or(0, |&(_, value)| value);
        set_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target_of(&meta),
            saved.saturating_add(1),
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
        return Err(RuleError::internal("哄睡指标缺少奖励定义"));
    }
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        // 历史任务表沿用旧物品类型编号，按活动代币、干员或家具实际归属发放。
        let item_type = match reward.id.as_str() {
            ORIGINAL_COIN | RERUN_COIN => "ACTIVITY_ITEM",
            "char_4194_rmixer" => "CHAR",
            "mod_unlock_token" => "MATERIAL",
            id if id.starts_with("furni_") => "FURN",
            _ => return Err(RuleError::internal("哄睡指标奖励类型无效")),
        };
        let reward = RewardBundle::new(&reward.id, reward.count, item_type);
        if meta.mission_group == RERUN && item_type == "FURN" {
            rewards.extend(crate::grant::replicate_furniture(
                state, pkg, RERUN, &reward,
            )?);
        } else {
            rewards.push(reward);
        }
    }
    Ok(rewards)
}

pub(super) fn confirm_gunsmith_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !claim_open(state, pkg, now, activity_id) {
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
