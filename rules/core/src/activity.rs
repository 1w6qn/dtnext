pub mod april_fool;
pub mod boss_rush;
pub mod dyn_act;
mod events;
pub mod retro;
mod side_story;
pub mod story_collection;
pub mod tables;
pub mod wallet;
pub mod window;

use dtnext_data::Package;
use dtnext_state::PlayerState;

pub use events::{act9d0, act13d5};
pub use side_story::{act25side, act38side, act42side, act44side, act46side};

pub const MAIN_ENTRY: &str = "main_01-10";
pub const STAGE_3_8: &str = "main_03-08";

pub fn stage_3_8_cleared(state: &mut PlayerState) -> bool {
    stage_cleared(state, STAGE_3_8)
}

pub fn main_entry_cleared(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}

pub fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state.get_i64_or_zero(&["dungeon", "stages", stage, "state"])
}

pub fn stage_cleared(state: &mut PlayerState, stage: &str) -> bool {
    crate::stage::rank_passed(stage_state(state, stage))
}

pub fn halfidle_stage_belongs(stage: &str) -> bool {
    stage.starts_with("act1halfidle_")
}

pub fn is_boss_rush(package: &Package, id: &str) -> bool {
    tables::verified_basic(package, id, "BOSS_RUSH").is_some()
}

pub fn boss_rush_stage_belongs(package: &Package, stage: &str) -> bool {
    stage
        .split_once('_')
        .is_some_and(|(id, _)| id.ends_with("bossrush") && is_boss_rush(package, id))
}

pub fn is_legacy_autochess(activity_id: &str) -> bool {
    matches!(activity_id, "act1autochess" | "act2autochess")
}
