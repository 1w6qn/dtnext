//! 战报与关卡存档各自提供观测值，统一由任务执行层归并进度。

use super::*;
use ProgressUpdate::{Accumulate, Maximum};

fn contains_stage(meta: &MissionDef, stage_id: &str) -> bool {
    param_at(meta, 1).split('^').any(|id| id == stage_id)
}

pub(crate) fn advance_stage(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
    let mut event = MissionExecutor::new(state, pkg).excluding(rules.external_progress);
    let mut touched = 0;
    for template in [MissionTemplate::CompleteMainStage, MissionTemplate::CompleteStage, MissionTemplate::CompleteAnyStage] {
        touched += event.apply(template, |state, meta| {
            if (template == MissionTemplate::CompleteStage && param_at(meta, 0) != "0")
                || !contains_stage(meta, stage_id)
            {
                return None;
            }
            // 多关卡目标需要同时考虑各关星级和次数，不能只取本关的 completeTimes。
            counter_or_stage_progress(state, meta).map(Maximum)
        })?;
    }
    touched += unlock_ready_missions(state, pkg, rules)?;
    touched += sync_sub_missions(state, pkg)?;
    Ok(touched)
}

/// 战斗结算按退款后的净消耗累计理智。
pub fn on_cost_ap(state: &mut PlayerState, pkg: &Package, ap: i64) -> Result<usize, RuleError> {
    MissionEvent::SanitySpent(ap).dispatch(state, pkg)
}

fn periodic(meta: &MissionDef) -> bool {
    matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE)
}

pub(crate) fn advance_battle(
    state: &mut PlayerState,
    pkg: &Package,
    ctx: &BattleMissionCtx,
    main_boss_kills: impl Fn() -> i64,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
    let mut event = MissionExecutor::new(state, pkg).excluding(rules.external_progress);
    let mut touched = 0;
    let rank = ctx.complete_state;
    touched += event.apply(MissionTemplate::CompleteStage, |_, meta| {
        let hit = match param_at(meta, 0) {
            "3" => ctx.is_practice && rank >= 2,
            _ if ctx.is_practice => false,
            "0" => rank >= 2 && contains_stage(meta, &ctx.stage_id),
            "2" => rank >= int_or(param_at(meta, 1), 2),
            "4" => rank >= 3 && ctx.stage_id.contains("#f#"),
            _ => false,
        };
        hit.then_some(Accumulate(1))
    })?;
    if ctx.is_practice {
        return Ok(touched);
    }

    // 代理指挥+只提交一场战报，日周常使用已经扣除接管、降档的成功场数。
    let runs = |meta: &MissionDef| if periodic(meta) { ctx.complete_times.max(1) } else { 1 };
    if rank >= 2 {
        touched += event.apply(MissionTemplate::CompleteMainStage, |_, meta| {
            (param_at(meta, 1) == ctx.stage_id).then_some(Accumulate(1))
        })?;
    }
    touched += event.apply(MissionTemplate::CompleteAnyStage, |_, meta| {
        (rank >= int_or(param_at(meta, 2), 2) && contains_stage(meta, &ctx.stage_id))
            .then_some(Accumulate(1))
    })?;
    touched += event.apply(MissionTemplate::CompleteStageAnyType, |_, meta| {
        (rank >= int_or(param_at(meta, 2), 2)).then(|| Accumulate(runs(meta)))
    })?;
    for (template, hit) in [
        (MissionTemplate::StageWithAssistChar, rank >= 2 && ctx.assist_friend),
        (MissionTemplate::StageWithReplay, ctx.is_replay),
        (MissionTemplate::TakeOverReplay, ctx.auto_replay_cancelled),
        (MissionTemplate::CompleteCampaign, rank >= 2 && ctx.campaign),
    ] {
        if hit {
            touched += event.apply(template, |_, _| Some(Accumulate(1)))?;
        }
    }

    let mut boss_kills = None;
    touched += event.apply(MissionTemplate::StageWithEnemyKill, |_, meta| {
        if periodic(meta) && meta.param.len() == 2 {
            return (rank >= 2).then(|| {
                let count = boss_kills.get_or_insert_with(&main_boss_kills);
                Accumulate(count.saturating_mul(runs(meta)))
            });
        }
        // 两参数表示任意关，带关卡列表的变体只统计列表内的单场最高击杀。
        (!param_at(meta, 1).contains('_') || contains_stage(meta, &ctx.stage_id))
            .then_some(Maximum(ctx.kills))
    })?;
    touched += event.apply(MissionTemplate::BattleWithEnemyKill, |_, meta| {
        contains_stage(meta, &ctx.stage_id).then_some(Maximum(ctx.kills))
    })?;
    touched += event.apply(MissionTemplate::EnemyKillInAnyStage, |_, meta| {
        (rank >= int_or(param_at(meta, 2), 2))
            .then(|| Accumulate(ctx.kills.saturating_mul(runs(meta))))
    })?;
    if rank >= 2 {
        touched += unlock_ready_missions(state, pkg, rules)?;
        touched += sync_sub_missions(state, pkg)?;
    }
    Ok(touched)
}
