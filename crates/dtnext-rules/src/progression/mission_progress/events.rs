//! 养成、社交、招募与基建事件对任务进度的影响。

use super::*;

/// 分支 1 要求同时设置 Param[1] 名助战，按已达到的栏位数回算，不累计提交次数。
pub fn on_set_assist_char_list(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let index = mission_refresh_index(pkg);
    let mut touched = 0;
    for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if meta.template != "SetAssistCharList" || meta.ty != bucket
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let before = state.version();
            refresh_mission(state, pkg, &meta)?;
            touched += usize::from(state.version() != before);
        }
    }
    Ok(touched)
}

pub(crate) fn refresh_growth_counts(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    let index = mission_refresh_index(pkg);
    let mut touched = 0;
    for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if !matches!(meta.template.as_str(), "EvolveChar" | "UpgradeChar")
                || param_at(&meta, 0) != "1" || meta.ty != bucket || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let before = state.version();
            refresh_mission(state, pkg, &meta)?;
            touched += usize::from(state.version() != before);
        }
    }
    Ok(touched)
}

/// 强化次数与达到门槛的干员人数分别统计。
pub fn on_char_upgrade(
    state: &mut PlayerState,
    pkg: &Package,
    char_inst_id: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeChar", "0", 1)?;
    if char_inst_id > 0 {
        touched += refresh_growth_counts(state, pkg)?;
    }
    Ok(touched)
}

pub fn on_evolve_char(
    state: &mut PlayerState,
    pkg: &Package,
    _new_phase: i64,
) -> Result<usize, RuleError> {
    refresh_growth_counts(state, pkg)
}

/// 事件：DIY 房间布置（`DiyComfort`）。
///
/// 内容包参数两种形状：`[0, 目标房间数, 舒适度阈值]` 与 `[1, 宿舍总氛围值目标]`。
/// 两分支均按已建成宿舍快照回算，不能把同一房间反复保存视为新增宿舍或新增氛围值。
pub fn on_diy_comfort(
    state: &mut PlayerState,
    pkg: &Package,
    _comfort: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != "DiyComfort" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let Some((_, value)) = first_progress(state, &meta) else {
            continue;
        };
        let current = diy_comfort_value(state, &meta);
        if current < 0 {
            continue;
        }
        // 与其它状态回算保持一致：保留历史最高值及超过目标的真实总氛围值。
        let target = target_of(&meta);
        let next = value.max(current);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}
