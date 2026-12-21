use super::{stage_records, Package, PlayerState, RuleError};
use crate::act55side::{ID, MAIN_ENTRY, entered, rewarding, stage_open};

pub fn refresh_act55side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(());
    }
    stage_records::refresh_group(state, pkg, ID, stage_records::refresh_capped)
}

pub(crate) fn advance_act55side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    stage_id: &str,
) -> Result<(), RuleError> {
    if stage_id == MAIN_ENTRY || stage_open(pkg, stage_id, now) {
        refresh_act55side_missions(state, pkg, now)?;
    }
    Ok(())
}
