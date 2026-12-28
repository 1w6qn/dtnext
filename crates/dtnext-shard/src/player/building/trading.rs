use super::PlayerWorker;
use crate::ShardResult;
use dtnext_contract::response;
use dtnext_rules::{trading::DeliveryOutcome, RuleError, TradingConstants};

impl PlayerWorker {
    fn accrue_before_trade(&mut self, trading: &TradingConstants, ts: i64) -> Result<(), RuleError> {
        if !self.accrue_before_building_action(ts)? {
            dtnext_rules::accrue_trading_with_package(&mut self.player, trading, self.package.as_deref(), ts)?;
        }
        Ok(())
    }

    pub(crate) fn deliver_trade(
        &mut self,
        trading: &TradingConstants,
        ts: i64,
        slots: &[impl AsRef<str>],
        deliver: impl FnOnce(&mut dtnext_state::PlayerState, Option<&dtnext_data::Package>) -> Result<DeliveryOutcome, RuleError>,
    ) -> Result<DeliveryOutcome, RuleError> {
        self.accrue_before_trade(trading, ts)?;
        let package = self.package.as_deref();
        let delivered = deliver(&mut self.player, package)?;
        if delivered.count() > 0 {
            dtnext_rules::recompute_char_scales_at(&mut self.player, package, ts)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, slots, ts)?;
        Ok(delivered)
    }

    pub(crate) fn delivery_batch_reply(&mut self, delivered: DeliveryOutcome, rooms: usize) -> ShardResult {
        let mut map = serde_json::Map::new();
        for (slot_id, orders) in delivered.rooms {
            let gains = orders.iter().filter_map(|order| order.gain.as_ref())
                .map(|gain| gain.to_json()).collect();
            map.insert(slot_id, serde_json::Value::Array(gains));
        }
        let delivered_bytes = serde_json::to_vec(&map)?;
        tracing::info!(rooms, "deliveryBatchOrder");
        Ok(self.delta_reply(|delta| response::building_delivery_batch_order_body(&delivered_bytes, delta)))
    }

    pub(crate) fn edit_order<T>(
        &mut self,
        trading: &TradingConstants,
        now: i64,
        edit: impl FnOnce(&mut crate::PlayerState, Option<&crate::Package>) -> Result<T, RuleError>,
        changed: impl FnOnce(&T) -> bool,
    ) -> Result<T, RuleError> {
        self.accrue_before_trade(trading, now)?;
        let package = self.package.as_deref();
        let outcome = edit(&mut self.player, package)?;
        if changed(&outcome) && dtnext_rules::accrue::building_clock(&mut self.player).is_some() {
            dtnext_rules::recompute_char_scales_at(&mut self.player, package, now)?;
        }
        Ok(outcome)
    }
}
