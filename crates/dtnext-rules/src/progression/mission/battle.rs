//! 战斗事件先处理独立活动，再推进通用任务。

use super::*;
use dtnext_rules_core::mission::{act3d0_daily::advance, collection};

/// 关卡通关：推进 CompleteMainStage / CompleteAnyStage 模板的任务。
pub fn on_stage_cleared(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    _complete_times: i64,
) -> Result<usize, RuleError> {
    common::advance_stage(state, pkg, stage_id, &RULES)
}

/// 战斗结算后推进任务（关卡通关 / 助战 / 代理 / 接管 / 剿灭 / 击杀类模板）。
///
/// 语义对齐内容包 `mission_table` 参数位与参考实现 mission/templates/stage.ts：
/// 模板分支由 Param[0] 决定，目标位统一取 [`target_of`]；命中后按「单场最大值」或
/// 「累计 +1/本场数量」推进。事件累加不夹到 target（真实档存在 value > target 的超额样本）。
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

// 普通日、周常的双参数 StageWithEnemyKill 统计主线领袖，而非本场全部敌人。
// FBO 省略默认枚举值（主线 StageType 为零），仍按当前内容包解码。
fn main_boss_kills(pkg: &Package, ctx: &BattleMissionCtx, now: i64, enemies: &Value) -> i64 {
    let Some(rows) = enemies.as_array() else { return 0 };
    let Some(stage) = crate::activities::shared::stages::stage_record_at(pkg, &ctx.stage_id, now) else { return 0 };
    let ty = stage.str("StageType").or_else(|| {
        pkg.enum_name("enum__Torappu_StageType", stage.i64("StageType").unwrap_or_default())
    });
    if ty != Some("MAIN") {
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
    let rank_at = |params: &[String], index: usize| {
        params.get(index).and_then(|value| value.parse::<i64>().ok()).unwrap_or(2)
    };
    collection::advance(state, pkg, now, "CompleteStageAnyType", 1, |params| {
        params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 2)
    })?;
    advance_collection_branch(state, pkg, now, "CompleteStageOrCampaign", "0", 1)?;
    collection::advance(state, pkg, now, "EnemyKillInAnyStage", battle.kills, |params| {
        params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 2)
    })?;
    let stage = crate::activities::shared::stages::stage_record_at(pkg, battle.stage_id, battle.started_at);
    let stage_type = stage.as_ref().and_then(|row| {
        row.str("StageType").or_else(|| {
            pkg.enum_name("enum__Torappu_StageType", row.i64("StageType")?)
        })
    });
    if stage_type == Some("MAIN") && stage.as_ref().and_then(|row| row.i64("ApCost")).unwrap_or(0) > 0 {
        collection::advance(state, pkg, now, "CompleteMainStage", 1, |params| {
            params.first().is_some_and(|branch| branch == "0") && battle.rank >= rank_at(params, 1)
        })?;
    }
    if stage_type == Some("DAILY") && battle.stage_id.starts_with("wk_") {
        collection::advance(state, pkg, now, "CompleteDailyStage", 1, |params| {
            params.first().is_some_and(|branch| branch == "1")
                && params.get(1).is_some_and(|category| category == "MATERIAL")
        })?;
    }
    if matches!(stage_type, Some("MAIN" | "SUB" | "ACTIVITY" | "DAILY")) {
        let squad_chars = dtnext_rules_core::squad::squad_char_stats(state, battle.squad);
        collection::advance(state, pkg, now, "BattleFinishWithChar", 1, |params| {
            params.first().is_some_and(|branch| branch == "0")
                && params.get(1).is_some_and(|id| squad_chars.iter().any(|(char_id, _, _)| char_id == id))
                && battle.rank >= rank_at(params, 3)
        })?;
    }
    Ok(())
}

impl crate::activities::events::BattleMissions for PlayerState {
    fn advance_event_missions(
        &mut self,
        pkg: &Package,
        now: i64,
        ctx: &BattleMissionCtx,
    ) -> Result<(), RuleError> {
        on_battle_finish(self, pkg, now, ctx).map(|_| ())
    }
}
