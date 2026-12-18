//! 新角色首次同步和首次解锁基建共用的开局阶段。

use dtnext_state::PlayerState;

use crate::RuleError;

const PHASE: &[&str] = &["dnExt", "onboarding", "phase"];
const PENDING: i64 = 1;
const STARTED: i64 = 2;

pub fn mark_new(state: &mut PlayerState) -> Result<(), RuleError> {
    if !state.contains(PHASE) {
        state.set_i64(PHASE, PENDING)?;
    }
    Ok(())
}

pub fn pending(state: &mut PlayerState) -> bool {
    state.get_i64(PHASE) == Some(PENDING)
}

pub fn started(state: &mut PlayerState) -> bool {
    state.get_i64(PHASE) == Some(STARTED)
}

pub(crate) fn clear(state: &mut PlayerState) -> Result<(), RuleError> {
    state.remove_value(PHASE)?;
    Ok(())
}

pub(crate) fn mark_started(state: &mut PlayerState) -> Result<(), RuleError> {
    state.set_i64(PHASE, STARTED)?;
    Ok(())
}
