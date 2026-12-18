//! 规则共用的活动内容、期次与入口查询。

use dtnext_state::PlayerState;

pub mod window;
pub mod tables;
pub mod act9d0;
pub mod act13d5;
pub mod act25side;
pub mod act38side;
pub mod act42side;
pub mod act44side;
pub mod act46side;

pub fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
}

pub fn stage_cleared(state: &mut PlayerState, stage: &str) -> bool {
    stage_state(state, stage) >= 2
}

pub fn halfidle_stage_belongs(stage: &str) -> bool {
    stage.starts_with("act1halfidle_")
}
