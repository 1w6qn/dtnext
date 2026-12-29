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
        deliver: impl FnOnce(&mut dtnext_state::PlayerState, Option<&dtnext_data::Package>) -> Result<DeliveryOutcome, RuleError>,
    ) -> Result<DeliveryOutcome, RuleError> {
        self.edit_order(trading, ts, deliver, |delivered| delivered.count() > 0)
    }

    pub(crate) fn delivery_batch_reply(&mut self, delivered: DeliveryOutcome, rooms: usize) -> ShardResult {
        let mut map = serde_json::Map::new();
        for (slot_id, orders) in delivered.rooms {
            let gains = orders.iter().map(|order| order.gain.to_json()).collect();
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
        if changed(&outcome) {
            // 订单数和下一单类型会影响技能，不能用局部倒计时覆盖更早的心情、暖机事件。
            dtnext_rules::accrue::refresh_production(&mut self.player, package, &[], now)?;
        }
        Ok(outcome)
    }
}
