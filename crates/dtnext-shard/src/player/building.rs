mod manufacture;
mod trading;
mod workshop;

use super::PlayerWorker;
use dtnext_rules::RuleError;

impl PlayerWorker {
    pub(crate) fn accrue_before_building_action(&mut self, ts: i64) -> Result<bool, RuleError> {
        let package = self.package.as_deref();
        let timed = package.is_some() && dtnext_rules::accrue::building_clock(&mut self.player).is_some();
        if timed {
            dtnext_rules::accrue::accrue_building_outputs_to(&mut self.player, package, ts)?;
        }
        Ok(timed)
    }
}
