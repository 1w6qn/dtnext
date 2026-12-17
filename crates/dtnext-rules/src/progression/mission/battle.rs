//! 开战与关卡结算时的任务进度，含活动专属计数。

use super::*;

/// 关卡通关：推进 CompleteMainStage / CompleteAnyStage 模板的任务。
pub fn on_stage_cleared(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    _complete_times: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if mainss::permanent_activity(pkg, &meta).is_some() {
            continue;
        }
        let hit = match meta.template.as_str() {
            "CompleteMainStage" => meta.param.get(1).map(String::as_str) == Some(stage_id),
            // 只有分支 0（指定关卡列表）是「命中该关」语义；分支 2/3/4 由战斗事件处理。
            "CompleteStage" => {
                meta.param.first().map(String::as_str) == Some("0")
                    && meta
                        .param
                        .get(1)
                        .map(|joined| joined.split('^').any(|one| one == stage_id))
                        .unwrap_or(false)
            }
            "CompleteAnyStage" => meta
                .param
                .get(1)
                .map(|joined| joined.split('^').any(|one| one == stage_id))
                .unwrap_or(false),
            _ => false,
        };
        if !hit {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        // 从已落库的关卡状态回算，保留星级门槛、多关卡之和与进度单调性。
        // 不能把某一关 completeTimes 无条件当作 CompleteAnyStage 的完成值。
        let before = state.version();
        refresh_mission(state, pkg, &meta)?;
        if state.version() != before {
            touched += 1;
        }
    }
    touched += unlock_ready_missions(state, pkg)?;
    touched += sync_sub_missions(state, pkg)?;
    Ok(touched)
}

/// 战斗任务结算所需的 battleStart 凭证与战报数据。
#[derive(Debug, Clone, Default)]
pub struct BattleMissionCtx {
    pub stage_id: String,
    pub complete_state: i64,
    pub kills: i64,
    pub is_practice: bool,
    pub is_replay: bool,
    pub assist_friend: bool,
    pub auto_replay_cancelled: bool,
    pub campaign: bool,
    pub complete_times: i64,
}

/// 战斗开战事件：消耗理智类任务（CostAp 分支 0，按实际扣除理智累加）。
pub fn on_cost_ap(state: &mut PlayerState, pkg: &Package, ap: i64) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CostAp", ap)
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

// 普通日、周常的双参数 StageWithEnemyKill 统计主线领袖，而非本场全部敌人。
// FBO 省略默认枚举值（主线 StageType 为零），仍按当前内容包解码。
fn main_boss_kills(pkg: &Package, ctx: &BattleMissionCtx, now: i64, enemies: &Value) -> i64 {
    let Some(rows) = enemies.as_array() else { return 0 };
    let Some(stage) = crate::battle::stage_record_at(pkg, &ctx.stage_id, now) else { return 0 };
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
            || deepsea_stat_count(&key["isInvalidKilled"]) != 0
        {
            return None;
        }
        let enemy = pkg.record("enemy_handbook_table", "EnemyData", key["enemyId"].as_str()?)?;
        let level = pkg.enum_name("enum__Torappu_EnemyLevelType", enemy.i64("EnemyLevel")?)?;
        (level == "BOSS").then(|| deepsea_stat_count(&entry["Value"]))
    }).fold(0, i64::saturating_add)
}

pub fn on_battle_finish_with_enemy_stats(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ctx: &BattleMissionCtx,
    enemy_stats: &Value,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    let mut boss_kills = None;
    if !ctx.is_practice
        && matches!(ctx.complete_state, 2 | 3)
        && ctx.stage_id.starts_with("act13d5_")
    {
        touched += update_act13d5_missions(state, pkg, now, Some(ctx))?;
    }
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(touched);
    };
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.mission_group == act3d0_daily::GROUP
            || mainss::permanent_activity(pkg, &meta).is_some()
        {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let Some((cur_target, cur_value)) = first_progress(state, &meta) else {
            continue;
        };
        let branch = param_at(&meta, 0).to_string();
        // 演习没有真实通关/击杀/代理收益，只推进明确要求演习的任务。
        if ctx.is_practice && !(meta.template == "CompleteStage" && branch == "3") {
            continue;
        }
        // 代理指挥+只提交一场战报，实际成功场数已扣除接管、非三星等降档。
        let periodic = matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE);
        let runs = if periodic { ctx.complete_times.max(1) } else { 1 };
        let boss_task = periodic && meta.template == "StageWithEnemyKill" && meta.param.len() == 2;
        // 命中则返回本场增量（0 = 只按单场最大值推进，见 max_only_template）。
        let hit: Option<i64> = match meta.template.as_str() {
            // 分支 0：指定关卡列表内三星通关各计 1。
            "CompleteStage" if branch == "0" => {
                let joined = param_at(&meta, 1);
                if ctx.complete_state >= 2 && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 2：任意关卡通关状态达到 Param[1] 各计 1。
            "CompleteStage" if branch == "2" => {
                if ctx.complete_state >= int_or(param_at(&meta, 1), 2) {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 3：演习三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "3" => {
                if ctx.is_practice && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            // 分支 4：突袭关（#f#）三星通关各计 1（target = Param[1]）。
            "CompleteStage" if branch == "4" => {
                if ctx.stage_id.contains("#f#") && ctx.complete_state >= 3 {
                    Some(1)
                } else {
                    None
                }
            }
            // 文件主线：指定关卡通关（Param[1] 关卡、Param[2] 次数）。
            "CompleteMainStage" => {
                if param_at(&meta, 1) == ctx.stage_id && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            "CompleteAnyStage" => {
                let joined = param_at(&meta, 1);
                let need = int_or(param_at(&meta, 2), 2);
                if ctx.complete_state >= need && joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(1)
                } else {
                    None
                }
            }
            // 任意关卡达到 Param[2] 星通关，累计 Param[1] 次。
            "CompleteStageAnyType" => {
                if ctx.complete_state >= int_or(param_at(&meta, 2), 2) {
                    Some(runs)
                } else {
                    None
                }
            }
            // 携带助战干员通关（Param[2] 目标场次）。
            "StageWithAssistChar" => {
                if ctx.complete_state >= 2 && ctx.assist_friend {
                    Some(1)
                } else {
                    None
                }
            }
            "StageWithReplay" => {
                if ctx.is_replay {
                    Some(1)
                } else {
                    None
                }
            }
            // 手动接管代理作战（战报 autoReplayCancelled）。
            "TakeOverReplay" => {
                if ctx.auto_replay_cancelled {
                    Some(1)
                } else {
                    None
                }
            }
            // 剿灭作战通关（stageType = CAMPAIGN）。
            "CompleteCampaign" => {
                if ctx.campaign && ctx.complete_state >= 2 {
                    Some(1)
                } else {
                    None
                }
            }
            "StageWithEnemyKill" if boss_task => {
                if ctx.complete_state < 2 { continue; }
                let count = boss_kills.get_or_insert_with(|| main_boss_kills(pkg, ctx, now, enemy_stats));
                Some(count.saturating_mul(runs))
            }
            // 单场击杀：进度 = 历史单场最大击杀（两种数据形状：Param=[0,击杀数] 任意关，
            // 或 Param=[0,关卡列表(^),击杀数] 指定关）。
            "StageWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                let hit = if joined.contains('_') {
                    joined.split('^').any(|one| one == ctx.stage_id)
                } else {
                    true
                };
                if hit {
                    Some(0)
                } else {
                    None
                }
            }
            // 指定关卡单场击杀（Param=[0, 关卡列表(^), 目标击杀]；进度取单场最大值）。
            "BattleWithEnemyKill" => {
                let joined = param_at(&meta, 1);
                if joined.split('^').any(|one| one == ctx.stage_id) {
                    Some(0)
                } else {
                    None
                }
            }
            // 任意关卡累计击杀：门槛是 Param[2] 星通关，按本场击杀累加。
            "EnemyKillInAnyStage" => {
                if ctx.complete_state >= int_or(param_at(&meta, 2), 2) {
                    Some(ctx.kills.saturating_mul(runs))
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(delta) = hit else { continue };
        // 单场最大值模板（StageWithEnemyKill/BattleWithEnemyKill）由 kills 覆盖式推进；
        // 其余模板按本场增量累加（0 增量 = 未命中，跳过）。
        let value = if !boss_task && max_only_template(&meta.template) {
            ctx.kills.max(cur_value)
        } else {
            if delta <= 0 {
                continue;
            }
            cur_value.saturating_add(delta)
        };
        let target = target_of(&meta).max(1);
        let value = value.max(0);
        if value == cur_value && target == cur_target {
            continue;
        }
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, value)? {
            touched += 1;
        }
    }
    if ctx.complete_state >= 2 && !ctx.is_practice {
        // 关卡通关后：① 解锁 unlockCondition=StageCondition 的链中任务；② 解锁带关卡
        // 门槛的 SUB 新手任务组（参考实现 onStageCleared 末尾 syncSubMissions 同义）。
        touched += unlock_ready_missions(state, pkg)?;
        touched += sync_sub_missions(state, pkg)?;
    }
    Ok(touched)
}

pub(crate) fn on_act3d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
    clears: i64,
    net_tickets_spent: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "CompleteStageAct", clears, &|meta| {
        act3d0_daily::stage_matches(meta, stage_id, now)
    })?;
    act3d0_daily::advance(state, pkg, now, "CostETStageItem", net_tickets_spent, &|meta| {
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
    act3d0_daily::advance(state, pkg, now, "StageWithEnemyKill", kills, &|meta| {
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
    let stage = crate::battle::stage_record_at(pkg, battle.stage_id, battle.started_at);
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
        let squad_chars = crate::battle::squad_char_stats(state, battle.squad);
        collection::advance(state, pkg, now, "BattleFinishWithChar", 1, |params| {
            params.first().is_some_and(|branch| branch == "0")
                && params.get(1).is_some_and(|id| squad_chars.iter().any(|(char_id, _, _)| char_id == id))
                && battle.rank >= rank_at(params, 3)
        })?;
    }
    Ok(())
}
