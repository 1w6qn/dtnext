use dtnext_data::Package;
use dtnext_rules_core::mission::{
    collection::{record_operator, OperatorEvent},
    mission_only::record_char_exp,
    on_collection_char_training,
};
use dtnext_rules_core::special_operator::is_special_operator;
use dtnext_state::PlayerState;

use super::mission_progress;
use crate::RuleError;

pub(crate) enum CharGrowth {
    Training { exp: i64, gold: i64, previous_level: Option<i64> },
    Evolve { previous: i64, phase: i64, gold: Option<i64> },
    MaxLevelVoucher { previous: i64 },
}

pub(crate) fn char_created(state: &mut PlayerState, pkg: &Package, now: i64, char_id: &str) -> Result<(), RuleError> {
    if is_special_operator(pkg, char_id) {
        mission_progress::sync_special_training(state, pkg)?;
        mission_progress::sync_special_weekly(state, pkg, now)?;
    }
    Ok(())
}

pub(crate) fn record_char_growth(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    inst: i64,
    growth: CharGrowth,
) -> Result<(), RuleError> {
    let event = match growth {
        CharGrowth::Training { exp, gold, previous_level } => {
            mission_progress::on_char_upgrade(state, pkg, inst)?;
            record_char_exp(state, pkg, now, exp)?;
            on_collection_char_training(state, pkg, now, gold, exp)?;
            let Some(previous) = previous_level else { return Ok(()) };
            OperatorEvent::Level { previous }
        }
        CharGrowth::Evolve { previous, phase, gold } => {
            mission_progress::on_evolve_char(state, pkg, phase)?;
            // 精二直升券只推进干员达标条件，不结算养成消耗。
            if let Some(gold) = gold {
                on_collection_char_training(state, pkg, now, gold, 0)?;
            }
            OperatorEvent::Evolve { previous }
        }
        CharGrowth::MaxLevelVoucher { previous } => {
            mission_progress::refresh_growth_counts(state, pkg)?;
            OperatorEvent::Level { previous }
        }
    };
    record_operator(state, pkg, now, inst, event)
}
