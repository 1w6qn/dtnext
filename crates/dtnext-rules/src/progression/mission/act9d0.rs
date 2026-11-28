use super::*;
use crate::act9d0 as event;

pub fn refresh_act9d0_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    for id in event::active_ids(pkg, now, true).filter(|id| !event::custom_edition(id)) {
        touched += update_group(state, pkg, id, event::playing(pkg, id, now), None)?;
    }
    Ok(touched)
}

pub fn record_act9d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    ctx: &BattleMissionCtx,
    _extra_info: &Value,
    _enemy_stats: &Value,
) -> Result<usize, RuleError> {
    if ctx.is_practice || !matches!(ctx.complete_state, 2 | 3) {
        return Ok(0);
    }
    let Some(id) = event::edition_for_stage(pkg, &ctx.stage_id, started_at)
        .filter(|id| !event::custom_edition(id))
    else {
        return Ok(0);
    };
    update_group(state, pkg, id, true, Some(ctx))
}

fn update_group(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    playing: bool,
    battle: Option<&BattleMissionCtx>,
) -> Result<usize, RuleError> {
    if !event::entered(state, pkg, id) {
        return Ok(0);
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(0);
    };
    if !group_unlocked(state, &group) {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in &missions {
        touched += usize::from(update_mission(state, pkg, meta, playing, battle)?);
    }
    Ok(touched)
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    playing: bool,
    battle: Option<&BattleMissionCtx>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value.max(0));
    let matching_battle =
        battle.filter(|ctx| param_at(meta, 1).split('^').any(|id| id == ctx.stage_id));
    let number = |index| param_at(meta, index).parse::<i64>().ok();
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => {
            // 存档只记录最高评价。兑换期保留已经记录的任务进度。
            let cleared = if battle.is_some() {
                matching_battle
                    .is_some_and(|ctx| number(2).is_some_and(|rank| ctx.complete_state >= rank))
            } else {
                playing && evaluate_value(state, pkg, meta) > 0
            };
            (Some(1), saved.max(i64::from(cleared)))
        }
        ("CompleteStageAct", "0") => (
            number(2),
            saved.saturating_add(i64::from(matching_battle.is_some())),
        ),
        ("CompleteStageAct", "1") => {
            // 复刻继承关卡存档，但这些任务要求本期重新通关。
            let cleared = matching_battle
                .is_some_and(|ctx| number(3).is_some_and(|rank| ctx.complete_state >= rank));
            (number(2), saved.saturating_add(i64::from(cleared)))
        }
        ("EnemyKill", "0") => (
            number(2),
            saved.saturating_add(matching_battle.map_or(0, |ctx| ctx.kills.max(0))),
        ),
        _ => return Ok(false),
    };
    let Some(target) = target.filter(|&target| target > 0) else {
        return Ok(false);
    };
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !event::rewarding(pkg, activity_id, now) || !event::entered(state, pkg, activity_id) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(activity_id, claim, &group, &mut one);
    let mut seen = HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(*id)) {
        if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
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
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        let mut reward = reward.clone();
        // 骑兵与猎人复刻的部分奖励在任务表中省略了类型。
        if reward.item_type == "NONE" {
            reward.item_type = if reward.id.starts_with("furni_") {
                "FURN".into()
            } else {
                crate::item::item_type_name(pkg, &reward.id).ok_or_else(|| {
                    RuleError::internal(format!("活动任务奖励类型缺失：{}", reward.id))
                })?
            };
        }
        if reward.item_type == "FURN"
            && crate::grant::has_furniture_conversion(pkg, &meta.mission_group, &reward.id)
        {
            rewards.extend(crate::grant::replicate_furniture(
                state,
                pkg,
                &meta.mission_group,
                &reward,
            )?);
        } else {
            rewards.push(reward);
        }
    }
    Ok(rewards)
}
