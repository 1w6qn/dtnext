use dtnext_data::Package;
use dtnext_state::PlayerState;

pub mod april_fool;
pub mod retro;
pub mod act9d0;
pub mod act13d5;
pub mod act25side;
pub mod act38side;
pub mod act42side;
pub mod act44side;
pub mod act46side;
pub mod boss_rush;
pub mod dyn_act;
pub mod wallet;
pub mod window;
pub mod tables;
pub mod story_collection;

pub fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state.get_i64_or_zero(&["dungeon", "stages", stage, "state"])
}

pub fn stage_cleared(state: &mut PlayerState, stage: &str) -> bool {
    stage_state(state, stage) >= 2
}

pub fn halfidle_stage_belongs(stage: &str) -> bool {
    stage.starts_with("act1halfidle_")
}

pub fn is_boss_rush(package: &Package, id: &str) -> bool {
    package
        .record(
            crate::tables::ACTIVITY_TABLE,
            crate::tables::ACTIVITY_BASIC_INFO,
            id,
        )
        .and_then(|basic| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?))
        == Some("BOSS_RUSH")
}

pub fn boss_rush_stage_belongs(package: &Package, stage: &str) -> bool {
    stage
        .split_once('_')
        .is_some_and(|(id, _)| id.ends_with("bossrush") && is_boss_rush(package, id))
}

pub fn is_legacy_autochess(activity_id: &str) -> bool {
    matches!(activity_id, "act1autochess" | "act2autochess")
}
