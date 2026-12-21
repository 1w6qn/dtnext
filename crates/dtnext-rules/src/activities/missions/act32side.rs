use super::{stage_records, Package, PlayerState, RuleError};
use crate::act32side::{playing, rewarding, stage_belongs, unlocked, ID};

pub fn refresh_act32side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if rewarding(pkg, now) {
        update_board(state, pkg, None)?;
    }
    Ok(())
}

pub(crate) fn record_act32side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &str,
    rank: i64,
) -> Result<(), RuleError> {
    if matches!(rank, 2 | 3) && stage_belongs(stage) && playing(pkg, started_at) {
        update_board(state, pkg, Some(stage))?;
    }
    Ok(())
}

fn update_board(
    state: &mut PlayerState,
    pkg: &Package,
    cleared: Option<&str>,
) -> Result<(), RuleError> {
    if !unlocked(state) {
        return Ok(());
    }
    stage_records::refresh_group(state, pkg, ID, |state, pkg, meta| {
        stage_records::update_cumulative(state, pkg, meta, cleared)
    })
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> bool {
    rewarding(pkg, now) && unlocked(state)
}
