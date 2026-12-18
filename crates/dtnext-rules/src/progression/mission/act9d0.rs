use std::sync::OnceLock;

use super::*;
use crate::act9d0 as event;

type MissionGroup = (GroupDef, Vec<MissionDef>);
struct EditionMissions(HashMap<String, OnceLock<Option<MissionGroup>>>);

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
    let index = pkg.cached_projection(|| {
        EditionMissions(
            event::editions(pkg).map(|(id, _)| (id.to_owned(), OnceLock::new())).collect(),
        )
    });
    let Some((group, missions)) =
        index.0.get(id).and_then(|slot| slot.get_or_init(|| activity_missions(pkg, id)).as_ref())
    else {
        return Ok(0);
    };
    if !group_unlocked(state, group) {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in missions {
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
    let row = state.object_row(&state_path(&meta.ty, &meta.id));
    if row.as_ref().and_then(|row| row.get_i64("state")) == Some(MISSION_STATE_CLAIMED) {
        return Ok(false);
    }
    let known = row.as_ref().and_then(|row| binary_progress(row, MISSION_STATE_ACTIVE));
    if !conditions_met(state, pkg, meta) {
        return Ok(false);
    }
    let saved = known.unwrap_or_else(|| saved_value(state, meta).max(0));
    let matching_battle =
        battle.filter(|ctx| param_at(meta, 1).split('^').any(|id| id == ctx.stage_id));
    // 代理指挥+只上报一场。使用结算实际增加的通关数，接管或二星仍按一场计。
    let clears = matching_battle.map_or(0, |ctx| ctx.complete_times.max(1));
    let number = |index| param_at(meta, index).parse::<i64>().ok();
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => {
            // 存档只记录最高评价。兑换期保留已经记录的任务进度。
            if known == Some(1) {
                return Ok(false);
            }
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
            saved.saturating_add(clears),
        ),
        ("CompleteStageAct", "1") => {
            // 复刻继承关卡存档，但这些任务要求本期重新通关。
            let cleared = matching_battle
                .is_some_and(|ctx| number(3).is_some_and(|rank| ctx.complete_state >= rank));
            (number(2), saved.saturating_add(i64::from(cleared)))
        }
        ("EnemyKill", "0") => (
            number(2),
            saved.saturating_add(matching_battle.map_or(0, |ctx| {
                ctx.kills.max(0).saturating_mul(clears)
            })),
        ),
        _ => return Ok(false),
    };
    let Some(target) = target.filter(|&target| target > 0) else {
        return Ok(false);
    };
    if target == 1 && known == Some(value) {
        return Ok(false);
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    if !event::rewarding(pkg, activity_id, now) || !event::entered(state, pkg, activity_id) {
        return Ok(MissionOutcome::default());
    }
    confirm_activity_group(state, pkg, now, activity_id, claim)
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
                dtnext_rules_core::item::item_type_name(pkg, &reward.id).ok_or_else(|| {
                    RuleError::internal(format!("活动任务奖励类型缺失：{}", reward.id))
                })?
            };
        }
        if reward.item_type == "FURN"
            && dtnext_rules_core::reward::has_furniture_conversion(pkg, &meta.mission_group, &reward.id)
        {
            rewards.extend(dtnext_rules_core::reward::replicate_furniture(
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
