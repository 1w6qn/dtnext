//! 基建时间推进与设施规则。

pub use dtnext_rules_base::{
    accrue, building_report, building_skills, building_timeline, clue, formula_unlock,
    intimacy, manufacture, meeting_board, mood, resource_points, room, room_speed,
    specialization, trading, workshop, workshop_synth,
};

pub mod building_events;
pub mod building_push;
pub mod construction;
pub mod inspection;
pub mod diy;
pub mod furniture;
pub mod housing;
pub mod labor;
pub mod preset;
pub mod recycle;
