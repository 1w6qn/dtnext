mod room_policy;
pub use room_policy::{construction, diy, historical};

use dtnext_rules_core::{
    backflow, character, character::CharCostItem, ext, ext::{ext_get, ext_object_keys, ext_remove, ext_set},
    favor, item, medal, mission, random, reset, reset::next_daily_boundary, special_operator, RuleError,
};

// 这些开关记录首次启用的业务时间，后续同步不得移动起算点。
macro_rules! activation_switch {
    ($path:ident, $enabled:ident, $enable:ident $(,)?) => {
        pub fn $enabled(state: &mut dtnext_state::PlayerState) -> bool {
            $crate::building_timeline::ActivationFlag($path).enabled(state)
        }

        pub fn $enable(state: &mut dtnext_state::PlayerState, now: i64) -> dtnext_rules_core::RuleResult {
            let flag = $crate::building_timeline::ActivationFlag($path);
            if !flag.enabled(state) {
                flag.activate(state, now)?;
            }
            Ok(())
        }
    };
}

pub mod accrue;
pub mod building_report;
pub mod building_skills;
pub mod building_timeline;
pub mod clue;

pub mod formula;
pub use formula::formula_unlock;

pub mod intimacy;
pub mod manufacture;
pub mod meeting_board;
pub mod mood;
pub mod recycle;
pub mod resource_points;
pub mod room;
pub mod room_speed;
pub use building_skills::skill_text;
pub mod specialization;
pub mod trading;
pub mod workshop;
pub mod workshop_synth;

use accrue::BuildingConstants;
use clue::ClueConstants;
use manufacture::accrue_manufacture;
use trading::accrue_trading_with_package;
use building_skills::ActiveBuff;

pub use manufacture::{
    accelerate_solution, change_manufacture_solution, load_manufact_formulas,
    manufact_input_capacity, manufact_reduce_time_unit, settle_manufacture,
    AccelerateSolutionOutcome, ManufactFormula,
};
pub use mood::{buff_group_key, recompute_char_scales_at};
pub use room::{assign_char, room_capacity, FULL_AP};
pub use trading::{
    accelerate_order, delivery_order, load_trading_constants, refresh_trading_timeline,
    AccelerateOutcome, TradingConstants,
};
