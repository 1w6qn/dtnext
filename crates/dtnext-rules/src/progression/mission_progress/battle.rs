//! 开战与关卡结算时的通用任务进度。

use super::*;
use dtnext_rules_core::mission::uses_independent_counter;

/// 关卡通关：推进 CompleteMainStage / CompleteAnyStage 模板的任务。
pub(crate) fn advance_stage(
    state: &mut PlayerState,
    pkg: &Package,
    stage_id: &str,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if (rules.external_progress)(pkg, &meta) {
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
    touched += unlock_ready_missions(state, pkg, rules)?;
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

pub(crate) fn battle_stat_count(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or(0)
        .max(0)
}

pub(crate) fn advance_battle(
    state: &mut PlayerState,
    pkg: &Package,
    ctx: &BattleMissionCtx,
    main_boss_kills: impl Fn() -> i64,
    rules: &MissionRules,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    let mut boss_kills = None;
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(touched);
    };
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if uses_independent_counter(&meta) || (rules.external_progress)(pkg, &meta) {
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
                let count = boss_kills.get_or_insert_with(&main_boss_kills);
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
        touched += unlock_ready_missions(state, pkg, rules)?;
        touched += sync_sub_missions(state, pkg)?;
    }
    Ok(touched)
}
