use super::{stage_records, Package, PlayerState, RuleError};
use crate::act36side::{ID, entered, is_stage, playing, rewarding};

pub(crate) fn refresh_act36side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if rewarding(pkg, now) {
        update_missions(state, pkg, None)?;
    }
    Ok(())
}

pub(crate) fn record_act36side_clear(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if matches!(rank, 2 | 3) && is_stage(stage) && playing(pkg, started_at) {
        update_missions(state, pkg, Some(stage))?;
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    pkg: &Package,
    cleared: Option<&str>,
) -> Result<(), RuleError> {
    if !entered(state) {
        return Ok(());
    }
    stage_records::refresh_group(state, pkg, ID, |state, pkg, meta| {
        stage_records::update_cumulative(state, pkg, meta, cleared)
    })
}
