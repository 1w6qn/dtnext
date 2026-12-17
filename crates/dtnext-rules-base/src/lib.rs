//! 基建技能、房间速度、心情与贸易订单计算。

use dtnext_rules_core::{ext, random, reset::next_daily_boundary, RuleError};
use room::room_capacity;

pub mod accrue;
pub mod building_skills;
pub mod construction;
pub mod diy;
pub mod formula;
pub mod formula_unlock;
pub mod historical;
pub mod mood;
pub mod recycle;
pub mod resource_points;
pub mod room;
pub mod room_speed;
pub mod skill_text;
pub mod specialization;
pub mod trading;
