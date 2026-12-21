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
        Ok(self.delta_reply(|delta| response::delivery_batch_order_body(&delivered_bytes, delta)))
    }

    /// 客户端响应类只有 result:int（无自定义内容），这里恒回 0（与服务端权威结果无关）。
    pub(crate) fn accelerate_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        if !dtnext_rules::labor::assist_unlocked(&mut self.player, self.package.as_deref()) {
            return Ok(self.delta_reply(|delta| response::accelerate_order_body(0, delta)));
        }
        if let Some(order_id) = order_id {
            self.accrue_before_trade(trading, ts)?;
            let package = self.package.clone();
            let outcome = dtnext_rules::accelerate_order(
                &mut self.player,
                trading,
                slot_id,
                order_id,
                cost,
                ts,
                package.as_deref(),
            )?;
            if outcome.applied && dtnext_rules::accrue::building_clock(&mut self.player).is_some() {
                dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)?;
            }
            tracing::info!(
                slot = slot_id,
                order_id = order_id,
                applied = outcome.applied,
                drone_cost = outcome.drone_cost,
                "accelerateOrder"
            );
        } else {
            tracing::warn!(
                slot = slot_id,
                "accelerateOrder missing orderId; empty delta"
            );
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, &[slot_id], ts)?;
        Ok(self.delta_reply(|delta| response::accelerate_order_body(0, delta)))
    }

    pub(crate) fn change_strategy_response(
        &mut self,
        now: i64,
        slot_id: &str,
        strategy: &str,
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_building_action(now)?;
        let outcome = dtnext_rules::trading::change_strategy_with_constants(
            &mut self.player, trading, slot_id, strategy,
        )?;
        tracing::info!(
            slot = slot_id,
            found = outcome.room_found,
            changed = outcome.changed,
            "changeStrategy"
        );
        Ok(self.delta_reply(response::change_strategy_body))
    }

    pub(crate) fn change_sale_solution_response(
        &mut self,
        now: i64,
        slot_id: &str,
        strategy: Option<&str>,
        stock_limit: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        let timed = self.accrue_before_building_action(now)?;
        let outcome = dtnext_rules::change_sale_solution(
            &mut self.player,
            trading,
            slot_id,
            strategy,
            stock_limit,
        )?;
        if timed && outcome.changed {
            if let Some(package) = self.package.as_deref() {
                if dtnext_rules::trading::LONG_ORDER_MOOD.enabled(&mut self.player) {
                    dtnext_rules::mood::refresh_trade_solution_mood(&mut self.player, package, now)?;
                } else {
                    dtnext_rules::trading::prepare_fixed_orders(&mut self.player, package, now)?;
                }
            }
            dtnext_rules::refresh_trading_timeline(&mut self.player, trading, &[slot_id], now)?;
        }
        tracing::info!(
            slot = slot_id,
            locked = outcome.strategy_locked,
            changed = outcome.changed,
            "changeSaleSolution"
        );
        Ok(self.delta_reply(response::change_sale_solution_body))
    }

    pub(crate) fn delete_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: i64,
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_trade(trading, ts)?;
        let outcome = dtnext_rules::delete_order(&mut self.player, slot_id, order_id)?;
        if outcome.removed && dtnext_rules::accrue::building_clock(&mut self.player).is_some() {
            dtnext_rules::recompute_char_scales_at(&mut self.player, self.package.as_deref(), ts)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, &[slot_id], ts)?;
        tracing::info!(
            slot = slot_id,
            order = order_id,
            removed = outcome.removed,
            remaining = outcome.remaining,
            "deleteOrder"
        );
        Ok(self.delta_reply(response::delete_order_body))
    }
}
