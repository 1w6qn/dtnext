use super::*;
use ProgressUpdate::{Accumulate, Maximum};

fn contains_stage(meta: &MissionDef, stage_id: &str) -> bool {
    param_at(meta, 1).split('^').any(|id| id == stage_id)
}

/// 战斗结算按退款后的净消耗累计理智。
pub fn on_cost_ap(state: &mut PlayerState, pkg: &Package, ap: i64) -> RuleResult<usize> {
    add_progress(state, pkg, MissionTemplate::CostAp, ap)
}

fn periodic(meta: &MissionDef) -> bool {
    matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE)
}

fn any_stage(event: &mut MissionExecutor<'_>, rank: i64, runs: i64, kills: i64) -> RuleResult<usize> {
    let mut touched = 0;
    for (template, amount) in [
        (MissionTemplate::CompleteStageAnyType, runs),
        (MissionTemplate::EnemyKillInAnyStage, kills),
    ] {
        if amount > 0 {
            touched += event.apply(template, |_, meta| {
                (rank >= int_or(param_at(meta, 2), 2)).then_some(Accumulate(amount))
            })?;
        }
    }
    Ok(touched)
}

pub(crate) fn on_campaign_sweep(state: &mut PlayerState, pkg: &Package, kills: i64) -> RuleResult<usize> {
    any_stage(&mut MissionExecutor::new(state, pkg), dtnext_rules_core::stage::PASS_STATE, 1, kills)
}

pub(crate) fn advance_battle(
    state: &mut PlayerState,
    pkg: &Package,
    ctx: &BattleMissionCtx,
    main_boss_kills: impl Fn() -> i64,
    rules: &MissionRules,
) -> RuleResult<usize> {
    let mut event = MissionExecutor::new(state, pkg).excluding(rules.external_progress);
    let mut touched = 0;
    let rank = ctx.complete_state;
    let passed = rank_passed(rank);
    let meets_rank = |meta: &MissionDef| rank >= int_or(param_at(meta, 2), 2);
    touched += event.apply(MissionTemplate::CompleteStage, |_, meta| {
        let hit = match (ctx.is_practice, param_at(meta, 0)) {
            (true, "3") => passed,
            (false, "0") => passed && contains_stage(meta, &ctx.stage_id),
            (false, "2") => rank >= int_or(param_at(meta, 1), 2),
            (false, "4") => rank >= 3 && ctx.stage_id.contains("#f#"),
            _ => false,
        };
        hit.then_some(Accumulate(1))
    })?;
    if ctx.is_practice {
        return Ok(touched);
    }

    let runs = ctx.runs();
    if passed {
        touched += event.apply(MissionTemplate::CompleteMainStage, |state, meta| {
            let required = param_at(meta, 1);
            (required == ctx.stage_id
                || dtnext_rules_core::mission::mainline_stage_cleared(state, required))
                .then_some(Maximum(1))
        })?;
    }
    touched += event.apply(MissionTemplate::CompleteAnyStage, |_, meta| {
        (meets_rank(meta) && contains_stage(meta, &ctx.stage_id)).then_some(Maximum(1))
    })?;
    touched += any_stage(&mut event, rank, runs, ctx.total_kills())?;
    for (template, hit) in [
        (MissionTemplate::StageWithAssistChar, passed && ctx.assist_friend),
        (MissionTemplate::StageWithReplay, passed && ctx.is_replay && !ctx.auto_replay_cancelled),
        (MissionTemplate::TakeOverReplay, ctx.auto_replay_cancelled),
        (MissionTemplate::CompleteCampaign, passed && ctx.campaign),
    ] {
        if hit {
            touched += event.apply(template, |_, _| Some(Accumulate(1)))?;
        }
    }

    let mut boss_kills = None;
    touched += event.apply(MissionTemplate::StageWithEnemyKill, |_, meta| {
        if periodic(meta) && meta.param.len() == 2 {
            return (passed).then(|| {
                let count = boss_kills.get_or_insert_with(&main_boss_kills);
                Accumulate(count.saturating_mul(runs))
            });
        }
        // 两参数表示任意关，带关卡列表的变体只统计列表内的单场最高击杀。
        (!param_at(meta, 1).contains('_') || contains_stage(meta, &ctx.stage_id))
            .then_some(Maximum(ctx.kills))
    })?;
    touched += event.apply(MissionTemplate::BattleWithEnemyKill, |_, meta| {
        contains_stage(meta, &ctx.stage_id).then_some(Maximum(ctx.kills))
    })?;
    if passed {
        touched += unlock_ready_missions(state, pkg, rules)?;
        touched += sync_sub_missions(state, pkg)?;
    }
    Ok(touched)
}
