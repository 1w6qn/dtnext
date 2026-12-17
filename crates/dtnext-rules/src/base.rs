//! 基建时间推进与设施规则。

pub use dtnext_rules_base::{building_skills, formula_unlock, resource_points, room_speed};
use dtnext_rules_base::{formula, historical, skill_text};

pub mod accrue;
pub mod building_events;
pub mod building_push;
pub mod building_report;
pub mod building_timeline;
pub mod clue;
pub mod construction;
pub mod inspection;
pub mod diy;
pub mod furniture;
pub mod housing;
pub mod intimacy;
pub mod labor;
pub mod manufacture;
pub mod meeting_board;
pub mod mood;
pub mod preset;
pub mod recycle;
pub mod room;
pub mod specialization;
pub mod trading;
pub mod workshop;
pub mod workshop_synth;
