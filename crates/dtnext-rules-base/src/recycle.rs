use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;
use dtnext_state::PlayerState;

const MOOD_COST_PROJECTION: &[&str] = &["building", "recycleMoodCostProjectionAt"];

pub fn mood_cost_projection_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, MOOD_COST_PROJECTION).is_some()
}

pub fn enable_mood_cost_projection(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !mood_cost_projection_enabled(state) {
        ext_set_i64(state, MOOD_COST_PROJECTION, now)?;
    }
    Ok(())
}
