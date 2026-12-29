use dtnext_rules_core::{
    backflow, character, reward::RewardBundle, ext, ext::{ext_get, ext_object_keys, ext_remove, ext_set},
    favor, item, medal, mission, random, reset, reset::next_daily_boundary, special_operator, RuleError,
};

// 这些开关记录首次启用的业务时间，后续同步不得移动起算点。
macro_rules! activation_switch {
    ($path:ident, $enabled:ident, $enable:ident $(,)?) => {
        pub fn $enabled(state: &mut dtnext_state::PlayerState) -> bool {
            $crate::timeline::ActivationFlag($path).enabled(state)
        }

        pub fn $enable(state: &mut dtnext_state::PlayerState, now: i64) -> dtnext_rules_core::RuleResult {
            let flag = $crate::timeline::ActivationFlag($path);
            if !flag.enabled(state) {
                flag.activate(state, now)?;
            }
            Ok(())
        }
    };
}

pub mod accrue;
pub mod clue;
pub mod formula;
pub mod intimacy;
pub mod manufacture;
pub mod mood;
pub mod recycle;
pub mod report;
pub mod room;
pub mod skills;
pub mod specialization;
pub mod timeline;
pub mod trading;
pub mod workshop;

pub use clue::board as meeting_board;
pub use formula::unlock as formula_unlock;
pub use room::{construction, diy, historical};
pub use skills::{points as resource_points, text as skill_text};

use accrue::BuildingConstants;
use clue::ClueConstants;
use manufacture::accrue_manufacture;
use trading::accrue_trading_with_package;
use skills::ActiveBuff;

pub use manufacture::{
    accelerate_solution, change_manufacture_solution, settle_manufacture,
    AccelerateSolutionOutcome, ManufactFormula,
};
pub use mood::{buff_group_key, recompute_char_scales_at};
pub use room::{assign_char, room_capacity, FULL_AP};
pub use trading::{
    accelerate_order, delivery_order, refresh_trading_timeline,
    AccelerateOutcome, TradingConstants,
};
