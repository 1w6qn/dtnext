//! 时间推进和工作状态判定共用的时钟与版本开关。
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;
use dtnext_state::PlayerState;

pub const CLOCK: &[&str] = &["building", "elapsedThrough"];
const IDLE_MOOD: &[&str] = &["building", "hireIdleMoodSince"];
const TIRED_WORK: &[&str] = &["building", "hireTiredWorkSince"];

pub fn building_clock(state: &mut PlayerState) -> Option<i64> {
    ext_get_i64(state, CLOCK)
}

pub fn hire_idle_mood_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, IDLE_MOOD).is_some()
}

pub fn enable_hire_idle_mood(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, IDLE_MOOD, now)?;
    Ok(())
}

pub fn hire_tired_work_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, TIRED_WORK).is_some()
}

pub fn enable_hire_tired_work(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, TIRED_WORK, now)?;
    Ok(())
}
