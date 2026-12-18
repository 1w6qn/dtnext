use dtnext_data::Package;
use dtnext_rules_core::mission::{
    collection::{record_operator, OperatorEvent},
    mission_only::record_char_exp,
    on_collection_char_training,
};
use dtnext_rules_core::special_operator::is_special_operator;
use dtnext_state::PlayerState;

use super::{mission_progress, retro_refresh};
use crate::account_events::{AccountProgress, CharGrowth};
use crate::RuleError;

impl AccountProgress for PlayerState {
    fn char_created(&mut self, pkg: &Package, now: i64, char_id: &str) -> Result<(), RuleError> {
        if is_special_operator(pkg, char_id) {
            mission_progress::sync_special_training(self, pkg)?;
            mission_progress::sync_special_weekly(self, pkg, now)?;
        }
        Ok(())
    }

    fn char_collected(&mut self, pkg: &Package, char_id: &str) -> Result<(), RuleError> {
        mission_progress::on_gain_team_char(self, pkg, char_id)?;
        Ok(())
    }

    fn record_char_growth(
        &mut self,
        pkg: &Package,
        now: i64,
        inst: i64,
        growth: CharGrowth,
    ) -> Result<(), RuleError> {
        let event = match growth {
            CharGrowth::Training { exp, gold, previous_level } => {
                mission_progress::on_char_upgrade(self, pkg, inst)?;
                record_char_exp(self, pkg, now, exp)?;
                on_collection_char_training(self, pkg, now, gold, exp)?;
                let Some(previous) = previous_level else { return Ok(()) };
                OperatorEvent::Level { previous }
            }
            CharGrowth::Evolve { previous, phase, gold } => {
                mission_progress::on_evolve_char(self, pkg, phase)?;
                // 精二直升券只推进干员达标条件，不结算养成消耗。
                if let Some(gold) = gold {
                    on_collection_char_training(self, pkg, now, gold, 0)?;
                }
                OperatorEvent::Evolve { previous }
            }
            CharGrowth::MaxLevelVoucher { previous } => {
                mission_progress::refresh_growth_counts(self, pkg)?;
                OperatorEvent::Level { previous }
            }
        };
        record_operator(self, pkg, now, inst, event)
    }

    fn assist_list_changed(&mut self, pkg: &Package) -> Result<(), RuleError> {
        mission_progress::on_set_assist_char_list(self, pkg)?;
        Ok(())
    }

    fn checkin_claimed(&mut self, pkg: &Package, now: i64) -> Result<(), RuleError> {
        retro_refresh::claim_on_checkin(self, pkg, now)?;
        Ok(())
    }
}
