use super::*;
use dtnext_rules_core::mission::{act3d0_daily::advance, collection};
use crate::activities::shared::stages::stage_record_at;

// 官服存档允许进度超过目标，事件累加不能在目标值截断。
pub fn on_battle_finish(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &BattleMissionCtx,
) -> Result<usize, RuleError> {
    on_battle_finish_with_enemy_stats(state, pkg, now, ctx, &Value::Null)
}

pub fn on_battle_finish_with_enemy_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &BattleMissionCtx,
    enemy_stats: &Value,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if !ctx.is_practice
        && matches!(ctx.complete_state, 2 | 3)
        && ctx.stage_id.starts_with("act13d5_")
    {
        touched += update_act13d5_missions(state, pkg, now, Some(ctx))?;
    }
    touched += common::advance_battle(
        state, pkg, ctx, || main_boss_kills(pkg, ctx, now, enemy_stats), &RULES,
    )?;
    Ok(touched)
}

// FBO 省略为零的 StageType，主线关卡仍要参与收集和日周常任务。
fn stage_type<'a>(pkg: &'a Package, stage: Record<'a>) -> Option<&'a str> {
    stage.str("StageType").or_else(|| {
        pkg.enum_name("enum__Torappu_StageType", stage.i64("StageType").unwrap_or(0))
    })
}

// 日周常的双参数 StageWithEnemyKill 只统计主线领袖。
fn main_boss_kills(pkg: &Package, ctx: &BattleMissionCtx, now: i64, enemies: &Value) -> i64 {
    let Some(rows) = enemies.as_array() else { return 0 };
    let Some(stage) = stage_record_at(pkg, &ctx.stage_id, now) else { return 0 };
    if stage_type(pkg, stage) != Some("MAIN") {
        return 0;
    }
    rows.iter().filter_map(|entry| {
        let key = &entry["Key"];
        if !matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
            || key["isInvalidKilled"].as_bool() == Some(true)
            || battle_stat_count(&key["isInvalidKilled"]) != 0
        {
            return None;
        }
        let enemy = pkg.record("enemy_handbook_table", "EnemyData", key["enemyId"].as_str()?)?;
        let level = pkg.enum_name("enum__Torappu_EnemyLevelType", enemy.i64("EnemyLevel")?)?;
        (level == "BOSS").then(|| battle_stat_count(&entry["Value"]))
    }).fold(0, i64::saturating_add)
}

pub(crate) fn on_act3d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    clears: i64,
    net_tickets_spent: i64,
) -> Result<(), RuleError> {
    advance(state, pkg, now, "CompleteStageAct", clears, &|meta| {
        act3d0_daily::stage_matches(meta, stage_id, now)
    })?;
    advance(state, pkg, now, "CostETStageItem", net_tickets_spent, &|meta| {
        param_at(meta, 1) == "et_ObsidianPass"
    })?;
    Ok(())
}

pub(crate) fn on_act3d0_enemy_kills(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kills: i64,
) -> Result<(), RuleError> {
    advance(state, pkg, now, "StageWithEnemyKill", kills, &|meta| {
        param_at(meta, 0) == "1"
    })?;
    Ok(())
}

pub(crate) struct CollectionBattle<'a> {
    pub stage_id: &'a str,
    pub started_at: i64,
    pub ap_spent: i64,
    pub rank: i64,
    pub kills: i64,
    pub campaign: bool,
    pub squad: &'a Value,
}

pub(crate) fn on_collection_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    battle: &CollectionBattle<'_>,
) -> Result<(), RuleError> {
    if battle.rank >= 2
        && matches!(battle.stage_id, "main_00-11" | "main_01-10")
        && collection::needs_refresh(state, pkg, now)
    {
        collection::refresh(state, pkg, now)?;
    }
    advance_collection_branch(state, pkg, now, "CostAp", "0", battle.ap_spent)?;
    if battle.campaign {
        advance_collection_branch(state, pkg, now, "CompleteCampaign", "1", battle.kills)?;
    }
    advance_collection_branch(state, pkg, now, "StageWithEnemyKill", "1", battle.kills)?;
    if battle.rank < 2 {
        return Ok(());
    }
    let qualifies = |params: &[String], rank_index: usize| {
        params.first().is_some_and(|branch| branch == "0")
            && params.get(rank_index).is_none_or(|rank| battle.rank >= int_or(rank, 2))
    };
    let any_stage = |params: &[String]| qualifies(params, 2);
    collection::advance(state, pkg, now, "CompleteStageAnyType", 1, any_stage)?;
    advance_collection_branch(state, pkg, now, "CompleteStageOrCampaign", "0", 1)?;
    collection::advance(state, pkg, now, "EnemyKillInAnyStage", battle.kills, any_stage)?;
    let Some(stage) = stage_record_at(pkg, battle.stage_id, battle.started_at) else { return Ok(()) };
    let kind = stage_type(pkg, stage);
    if kind == Some("MAIN") && stage.i64("ApCost").is_some_and(|cost| cost > 0) {
        collection::advance(state, pkg, now, "CompleteMainStage", 1, |params| qualifies(params, 1))?;
    }
    if kind == Some("DAILY") && battle.stage_id.starts_with("wk_") {
        collection::advance(state, pkg, now, "CompleteDailyStage", 1, |params| {
            params.first().is_some_and(|branch| branch == "1")
                && params.get(1).is_some_and(|category| category == "MATERIAL")
        })?;
    }
    if matches!(kind, Some("MAIN" | "SUB" | "ACTIVITY" | "DAILY")) {
        let squad_chars = dtnext_rules_core::squad::squad_char_stats(state, battle.squad);
        collection::advance(state, pkg, now, "BattleFinishWithChar", 1, |params| {
            qualifies(params, 3)
                && params.get(1).is_some_and(|id| squad_chars.iter().any(|(char_id, _, _)| char_id == id))
        })?;
    }
    Ok(())
}
