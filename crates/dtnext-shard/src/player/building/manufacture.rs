use super::PlayerWorker;
use dtnext_rules::{ManufactFormula, RuleError};
use std::collections::HashMap;

impl PlayerWorker {
    pub(crate) fn refresh_manufacture_action(
        &mut self,
        formulas: &HashMap<String, ManufactFormula>,
        slots: &[String],
        now: i64,
    ) -> Result<(), RuleError> {
        dtnext_rules::recompute_char_scales_at(&mut self.player, self.package.as_deref(), now)?;
        if let Some(package) = self.package.as_deref()
            .filter(|_| dtnext_rules::trading::PRODUCTION_IDLE.enabled(&mut self.player))
        {
            let trading = dtnext_rules::load_trading_constants(package);
            return dtnext_rules::building_timeline::refresh_events(
                &mut self.player, formulas, trading.as_ref(), now, Some(package),
            ).map_err(|error| RuleError::internal(error.to_string()));
        }
        for slot in slots {
            if let Some((next, _)) = dtnext_rules::building_timeline::tick_manufacture(&mut self.player, formulas, slot, now)
                .map_err(|error| RuleError::internal(error.to_string()))?
            {
                self.player.set_i64(&["building", "rooms", "MANUFACTURE", slot, "completeWorkTime"], next)?;
            }
        }
        Ok(())
    }
}
