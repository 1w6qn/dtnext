//! 既有规则负责变更；和分片处理一样，在动作成功后刷新受影响的时间线。
use super::*;

impl Model<'_> {
    pub(super) fn refresh_factory(
        &self,
        state: &mut PlayerState,
        slots: &[String],
        now: i64,
    ) -> Result<()> {
        rules::recompute_char_scales_at(state, self.tick.package, now)?;
        for slot in slots {
            if let Some((next, _)) =
                building::tick_manufacture(state, self.tick.formulas, slot, now)?
            {
                state.set_i64(
                    &["building", "rooms", "MANUFACTURE", slot, "completeWorkTime"],
                    next,
                )?;
            }
        }
        Ok(())
    }

    pub(super) fn collect(
        &self,
        state: &mut PlayerState,
        slots: &[String],
        supplement: i64,
        now: i64,
    ) -> Result<()> {
        rules::settle_manufacture(
            state,
            self.tick.package,
            self.tick.formulas,
            slots,
            supplement,
            self.input_capacity,
            now,
        )?;
        self.refresh_factory(state, slots, now)
    }

    pub(super) fn accelerate_factory(
        &self,
        state: &mut PlayerState,
        slot: &String,
        cost: Option<i64>,
        now: i64,
    ) -> Result<rules::AccelerateSolutionOutcome> {
        let result = rules::accelerate_solution(
            state,
            self.tick.formulas,
            slot,
            cost,
            self.manufact_drone_unit,
            now,
        )?;
        if result.applied {
            self.refresh_factory(state, std::slice::from_ref(slot), now)?;
        }
        Ok(result)
    }

    fn refresh_trade(&self, state: &mut PlayerState, slot: &str, now: i64) -> Result<()> {
        rules::recompute_char_scales_at(state, self.tick.package, now)?;
        rules::refresh_trading_timeline(state, self.trading, &[slot], now)?;
        Ok(())
    }

    pub(super) fn deliver_order(
        &self,
        state: &mut PlayerState,
        now: i64,
        slot: &str,
        id: i64,
    ) -> Result<Option<rules::trading::DeliveredOrder>> {
        let mut outcome = rules::delivery_order(state, self.tick.package, now, slot, Some(id))?;
        let receipt = outcome.rooms.get_mut(slot).and_then(Vec::pop);
        if receipt.is_some() {
            self.refresh_trade(state, slot, now)?;
        }
        Ok(receipt)
    }

    pub(super) fn accelerate_trade(
        &self,
        state: &mut PlayerState,
        slot: &str,
        id: i64,
        cost: i64,
        now: i64,
    ) -> Result<rules::AccelerateOutcome> {
        let result = rules::accelerate_order(
            state,
            self.trading,
            slot,
            id,
            Some(cost),
            now,
            self.tick.package,
        )?;
        if result.applied {
            rules::trading::accrue_trading_with_package(
                state,
                self.trading,
                self.tick.package,
                now,
            )?;
            self.refresh_trade(state, slot, now)?;
        }
        Ok(result)
    }
}
