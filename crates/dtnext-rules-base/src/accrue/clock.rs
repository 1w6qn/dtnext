use crate::building_timeline::ActivationFlag;
use crate::ext::ext_get_i64;
use dtnext_state::PlayerState;

pub const CLOCK: &[&str] = &["building", "elapsedThrough"];
pub const HIRE_IDLE_MOOD: ActivationFlag = ActivationFlag(&["building", "hireIdleMoodSince"]);
pub const HIRE_TIRED_WORK: ActivationFlag = ActivationFlag(&["building", "hireTiredWorkSince"]);

pub fn building_clock(state: &mut PlayerState) -> Option<i64> {
    ext_get_i64(state, CLOCK)
}
