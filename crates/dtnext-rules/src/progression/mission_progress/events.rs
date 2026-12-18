//! 养成与助战设置事件对任务进度的影响。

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
