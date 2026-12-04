//! 交易队列、出货、换配方与进度推进。

use super::PlayerWorker;
use dtnext_rules::building_report::{advance_delivery_missions, assist_report_add_trading, assist_report_gold};
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_rules::trading::{delivery_mission_items, DeliverySelection};
use dtnext_rules::{RuleError, TradingConstants};

impl PlayerWorker {
    fn accrue_before_trade(&mut self, trading: &TradingConstants, ts: i64) -> Result<(), RuleError> {
        if !self.accrue_before_building_action(ts)? {
            dtnext_rules::accrue_trading_with_package(&mut self.player, trading, self.package.as_deref(), ts)?;
        }
        Ok(())
    }

    /// 模块 #2：/building/settleSale —— 结算每个房间的全部库存订单，响应 {playerDataDelta}。
    pub(crate) fn settle_sale_response(
        &mut self,
        ts: i64,
        room_slot_ids: &[String],
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_trade(trading, ts)?;
        let mission_items =
            delivery_mission_items(&mut self.player, room_slot_ids, DeliverySelection::All);
        let outcome = dtnext_rules::settle_sale(
            &mut self.player,
            self.package.as_deref(),
            trading,
            room_slot_ids,
            ts,
        )
        .map_err(ShardError::from)?;
        if outcome.settled_orders > 0 {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, room_slot_ids, ts)
            .map_err(ShardError::from)?;
        advance_delivery_missions(&mut self.player, self.package.as_deref(), ts, &mission_items)?;
        // 副手报告日聚合：贸易站完成订单数 + 龙门币收益。
        assist_report_add_trading(
            &mut self.player,
            ts,
            assist_report_gold(&outcome.gains),
            outcome.settled_orders as i64,
        );
        tracing::info!(
            rooms = room_slot_ids.len(),
            orders = outcome.settled_orders,
            "settleSale"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_sale_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deliveryOrder —— 交付单笔订单（按 instId，缺省队首），响应 {playerDataDelta}。
    pub(crate) fn delivery_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_trade(trading, ts)?;
        let selection = order_id
            .map(DeliverySelection::Order)
            .unwrap_or(DeliverySelection::First);
        let mission_items =
            delivery_mission_items(&mut self.player, &[slot_id.to_string()], selection);
        let outcome = dtnext_rules::delivery_order(
            &mut self.player,
            self.package.as_deref(),
            ts,
            slot_id,
            order_id,
        )
        .map_err(ShardError::from)?;
        if outcome.delivered {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
            advance_delivery_missions(&mut self.player, self.package.as_deref(), ts, &mission_items)?;
            // 副手报告日聚合：完成 1 单 + 龙门币收益。
            assist_report_add_trading(&mut self.player, ts, assist_report_gold(&outcome.gains), 1);
        }
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            order_id = order_id,
            delivered = outcome.delivered,
            gains = outcome.gains.len(),
            "deliveryOrder"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delivery_order_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deliveryBatchOrder —— 批量交付，响应 {delivered, playerDataDelta}。
    pub(crate) fn delivery_batch_order_response(
        &mut self,
        ts: i64,
        slot_list: &[String],
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_trade(trading, ts)?;
        // 规则会清空库存，副手报告需要的完成订单数必须在调用前统计。
        let mission_items =
            delivery_mission_items(&mut self.player, slot_list, DeliverySelection::All);
        let orders = mission_items.len() as i64;
        let delivered = dtnext_rules::delivery_batch(
            &mut self.player,
            self.package.as_deref(),
            ts,
            slot_list,
        )
        .map_err(ShardError::from)?;
        if orders > 0 {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, slot_list, ts)
            .map_err(ShardError::from)?;
        advance_delivery_missions(&mut self.player, self.package.as_deref(), ts, &mission_items)?;
        // 副手报告日聚合：本次批量交付完成的订单数 + 龙门币收益。
        if orders > 0 {
            let gold: i64 = delivered
                .values()
                .flatten()
                .map(|bundle| {
                    if bundle.id == "4001" || bundle.ty == "GOLD" {
                        bundle.count.max(0)
                    } else {
                        0
                    }
                })
                .sum();
            assist_report_add_trading(&mut self.player, ts, gold, orders);
        }
        let mut map = serde_json::Map::new();
        for (slot_id, gains) in &delivered {
            let bundles: Vec<serde_json::Value> =
                gains.iter().map(|bundle| bundle.to_json()).collect();
            map.insert(slot_id.clone(), serde_json::Value::Array(bundles));
        }
        let delivered_bytes = serde_json::to_vec(&map).unwrap_or_else(|_| b"{}".to_vec());
        tracing::info!(rooms = slot_list.len(), "deliveryBatchOrder");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delivery_batch_order_body(
                &delivered_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/accelerateOrder —— 用无人机加速订单，响应 {result, playerDataDelta}。
    ///
    /// 客户端响应类只有 result:int（无自定义内容），这里恒回 0（与服务端权威结果无关）。
    pub(crate) fn accelerate_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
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
            )
            .map_err(ShardError::from)?;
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
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::accelerate_order_body(0, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeStrategy。
    pub(crate) fn change_strategy_response(
        &mut self,
        now: i64,
        slot_id: &str,
        strategy: &str,
    ) -> ShardResult {
        self.accrue_before_building_action(now)?;
        let outcome = dtnext_rules::change_strategy(&mut self.player, slot_id, strategy)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            found = outcome.room_found,
            changed = outcome.changed,
            "changeStrategy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_strategy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeSaleSolution（O_DIAMOND 站级门控）。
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
        )
        .map_err(ShardError::from)?;
        if timed && outcome.changed {
            if let Some(package) = self.package.as_deref() {
                if dtnext_rules::trading::long_order_mood_enabled(&mut self.player) {
                    dtnext_rules::mood::refresh_trade_solution_mood(&mut self.player, package, now)?;
                } else {
                    dtnext_rules::trading::prepare_fixed_orders(&mut self.player, package, now)?;
                }
            }
            dtnext_rules::refresh_trading_timeline(&mut self.player, trading, &[slot_id.to_owned()], now)?;
        }
        tracing::info!(
            slot = slot_id,
            locked = outcome.strategy_locked,
            changed = outcome.changed,
            "changeSaleSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_sale_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deleteOrder。
    pub(crate) fn delete_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: i64,
        trading: &TradingConstants,
    ) -> ShardResult {
        self.accrue_before_trade(trading, ts)?;
        let outcome = dtnext_rules::delete_order(&mut self.player, slot_id, order_id)
            .map_err(ShardError::from)?;
        if outcome.removed && dtnext_rules::accrue::building_clock(&mut self.player).is_some() {
            dtnext_rules::recompute_char_scales_at(&mut self.player, self.package.as_deref(), ts)?;
        }
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            order = order_id,
            removed = outcome.removed,
            remaining = outcome.remaining,
            "deleteOrder"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delete_order_body(part.as_bytes())),
            gzip: false,
        })
    }
}
