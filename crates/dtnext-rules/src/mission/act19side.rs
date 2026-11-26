use super::*;
use crate::act19side::{edition_at, entered, ORIGINAL, RERUN};

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(crate) fn refresh_act19side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if let Some(edition) = edition_at(pkg, now, true) {
        update_missions(state, pkg, edition, None)?;
    }
    Ok(())
}

pub(crate) fn record_act19side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage_id: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if !matches!(rank, 2 | 3) {
        return Ok(());
    }
    if let Some(edition) = edition_at(pkg, started_at, false) {
        update_missions(state, pkg, edition, Some((stage_id, rank)))?;
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    edition: &str,
    battle: Option<(&str, i64)>,
) -> Result<(), RuleError> {
    if !entered(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, edition) else {
        return Ok(());
    };
    if group_unlocked(state, &group) {
        for meta in &missions {
            update_mission(state, pkg, meta, battle)?;
        }
    }
    Ok(())
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<(&str, i64)>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0));
    let stage_matches = |stage_id| param_at(meta, 1).split('^').any(|id| id == stage_id);
    let target = target_of(meta);
    let value = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => saved.max(evaluate_value(state, pkg, meta)),
        ("CompleteStageAct", "0") => {
            // 两期各自计数，关卡存档中的历次通关数跨期共享。
            saved.saturating_add(i64::from(battle.is_some_and(|(id, _)| stage_matches(id))))
        }
        ("CompleteStageAct", "1") => {
            let reached = battle.is_some_and(|(id, rank)| {
                stage_matches(id)
                    && param_at(meta, 3)
                        .parse::<i64>()
                        .is_ok_and(|min| rank >= min)
            });
            saved.max(i64::from(reached))
        }
        _ => return Ok(false),
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(super) fn claim_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        // 历史任务表中的类型值在现行 schema 下可能被译为其它枚举名。
        let item_type = match reward.id.as_str() {
            id if id.starts_with("furni_") => "FURN".to_owned(),
            "char_135_halo" => "CHAR".to_owned(),
            id => crate::item::item_type_name(pkg, id)
                .ok_or_else(|| RuleError::internal(format!("绿野幻梦任务奖励定义缺失：{id}")))?,
        };
        let reward = RewardBundle::new(&reward.id, reward.count, item_type);
        if meta.mission_group == RERUN && reward.item_type == "FURN" {
            rewards.extend(crate::grant::replicate_furniture(
                state, pkg, RERUN, &reward,
            )?);
        } else {
            rewards.push(reward);
        }
    }
    Ok(rewards)
}

pub(super) fn confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if edition_at(pkg, now, true) != Some(id) || !entered(state) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(id, claim, &group, &mut one);
    let mut seen = HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(*id)) {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
