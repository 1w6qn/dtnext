use super::{stage_records, Package, PlayerState, RuleError};
use crate::act54side::{ID, entered, rewarding};

pub(crate) fn refresh_act54side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !rewarding(pkg, now) || !entered(state) {
        return Ok(());
    }
    stage_records::refresh_group(state, pkg, ID, stage_records::refresh_capped)
}
