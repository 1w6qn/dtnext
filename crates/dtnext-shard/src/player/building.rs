//! 基建操作的规则调用和客户端响应。

use super::PlayerWorker;
use crate::building_report::{
    advance_delivery_missions, assist_report_add_manufacture, assist_report_add_trading,
    assist_report_favor_snapshot, assist_report_gold, assist_report_read,
    assist_report_record_assist_change,
};
use crate::{anyhow_to_shard, business_error, ClueOp, ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_rules::trading::{delivery_mission_items, DeliverySelection};
use dtnext_rules::{ClueConstants, FurnitureIndex, ManufactFormula, RuleError, TradingConstants};
use std::collections::HashMap;

impl PlayerWorker {
    pub(crate) fn settle_recycle_room_response(
        &mut self,
        package: &Package,
        now: i64,
        room_slot_ids: &[String],
    ) -> ShardResult {
        let rewards = dtnext_rules::recycle::settle(&mut self.player, package, now, room_slot_ids)?;
        let rewards = Self::granted_items_json(&rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_recycle_room_body(&rewards, part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn boost_recycle_room_response(
        &mut self,
        package: &Package,
        now: i64,
        room_slot_id: &str,
        costs: &[dtnext_rules::grant::RewardBundle],
    ) -> ShardResult {
        dtnext_rules::recycle::boost(&mut self.player, package, now, room_slot_id, costs)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::boost_recycle_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/settleManufacture —— 结算制造站产出，响应 {supplement, playerDataDelta}。
    ///
    /// supplement 对齐参考实现：值为结算的房间数（前端用它判断是否有房间被处理）。
    pub(crate) fn settle_manufacture_response(
        &mut self,
        ts: i64,
        room_slot_ids: &[String],
        supplement: i64,
        input_capacity: i64,
        formulas: &HashMap<String, ManufactFormula>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let timed = self.accrue_before_building_action(ts)?;
        let outcome = dtnext_rules::settle_manufacture(
            &mut self.player,
            self.package.as_deref(),
            formulas,
            room_slot_ids,
            supplement,
            input_capacity,
            ts,
        )?;
        if timed {
            self.refresh_manufacture_action(formulas, room_slot_ids, ts)?;
        }
        if let Some(pkg) = self.package.clone() {
            // 任务事件：制造站生产（ManufactureItem）。
            dtnext_rules::mission_on_manufacture_settle(
                &mut self.player,
                pkg.as_ref(),
                ts,
                &outcome.gained,
                outcome.produced_total,
            )?;
            if outcome.produced_total > 0 {
                dtnext_rules::medal_progress::settle_event_counter_medals(
                    &mut self.player,
                    &pkg,
                    ts,
                    "BuildingManufactureProductTimes",
                )?;
            }
        }
        // 副手报告日聚合：制造产出 itemId→{count,time}（time = 方案数×CostPoint/有效速度）。
        for (item_id, count, seconds) in &outcome.assist {
            assist_report_add_manufacture(&mut self.player, ts, item_id, *count, *seconds);
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_manufacture_body(
                outcome.rooms as i64,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/workshopSynthesis —— 合成，响应 {results, playerDataDelta}。
    ///
    /// `results` 在无实际合成时为 `null`（与参考实现一致），成功时为 `{type:3,id,count}`
    /// （`3` = `ItemType.MATERIAL`，`count` 是合成次数而不是产物总数）。
    pub(crate) fn workshop_synthesis_reply(&mut self, applied: Option<(&str, i64)>) -> ShardReply {
        tracing::info!(
            item = applied.map(|(item_id, _)| item_id),
            applied = applied.map(|(_, count)| count),
            "workshopSynthesis applied"
        );
        let results = match applied {
            Some((item_id, applied)) if applied > 0 => {
                let bundle = serde_json::json!({
                    "type": 3,
                    "id": item_id,
                    "count": applied,
                });
                serde_json::to_vec(&bundle).unwrap_or_else(|_| b"null".to_vec())
            }
            _ => b"null".to_vec(),
        };
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::workshop_synthesis_body(&results, part.as_bytes())),
            gzip: false,
        }
    }

    /// 模块 #2：/building/assignChar —— 派驻干员，响应 {playerDataDelta}。
    pub(crate) fn assign_char_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::assign_char(&mut self.player, package, now, room_slot_id, char_inst_ids)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(
                slot = room_slot_id,
                reject = ?reject,
                "assignChar rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::assign_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/batchChangeWorkChar —— 批量换班，响应 {playerDataDelta}。
    ///
    /// 参考实现返回 202（Accepted）；状态变化同样走 delta，pushMessage 的 num 只记日志。
    pub(crate) fn batch_change_work_char_response(
        &mut self,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_change_work_char(
            &mut self.player,
            package,
            now,
            room_slot_id,
            char_inst_ids,
        )?;
        tracing::info!(
            auto = outcome.auto,
            changed = outcome.changed_count,
            slots = ?outcome.changed_slots,
            "batchChangeWorkChar applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_change_work_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/batchRestChar —— 清岗 + 自动补宿舍，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn batch_rest_char_response(
        &mut self,
        now: i64,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_rest_char(&mut self.player, package, now, char_inst_ids)?;
        tracing::info!(
            removed = outcome.removed,
            filled = outcome.filled,
            changed = outcome.changed,
            "batchRestChar applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_rest_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/useOnePresetQueue —— 应用推荐预设队列，响应 {playerDataDelta}（HTTP 202）。
    pub(crate) fn use_one_preset_queue_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::room::use_one_preset_queue_at(
            &mut self.player,
            package,
            now,
            room_slot_id,
            index,
        )?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            chars = ?outcome.char_inst_ids,
            "useOnePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_one_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/addPresetQueue —— 追加预设队列，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn add_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        char_inst_ids: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::add_preset_queue(&mut self.player, room_slot_id, char_inst_ids)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "addPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::add_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deletePresetQueue —— 按下标删除，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn delete_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::delete_preset_queue(&mut self.player, room_slot_id, index)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "deletePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delete_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editPresetQueue —— 覆盖指定下标，响应 {playerDataDelta}（HTTP 200）。
    pub(crate) fn edit_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
        queue: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::edit_preset_queue(&mut self.player, room_slot_id, index, queue)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "editPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeBGM —— 未知音乐按参考实现回 400（BGM_UNKNOWN，body 来自契约）。
    pub(crate) fn change_bgm_response(
        &mut self,
        music_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_bgm(&mut self.player, package, music_id)
            .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(music = music_id, reject = ?reject, "changeBGM rejected");
            return Err(business_error(errors::BGM_UNKNOWN));
        }
        tracing::info!(
            music = music_id,
            changed = outcome.changed,
            "changeBGM applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_bgm_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setBuildingAssist —— 未知实例按参考实现回 400（CHAR_INST_NOT_FOUND）。
    pub(crate) fn set_building_assist_response(
        &mut self,
        package: Option<&Package>,
        constants: &dtnext_rules::BuildingConstants,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let before = assist_report_favor_snapshot(&mut self.player);
        let outcome = dtnext_rules::settings::set_building_assist_at(
            &mut self.player,
            package,
            constants,
            now,
            slot_type,
            char_inst_id,
        )
        .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(slot = slot_type, inst = char_inst_id, reject = ?reject, "setBuildingAssist rejected");
            return Err(business_error(errors::CHAR_INST_NOT_FOUND));
        }
        if let Some(at) = outcome.settled_at {
            assist_report_record_assist_change(&mut self.player, at, &before);
        }
        tracing::info!(
            slot = slot_type,
            inst = char_inst_id,
            changed = outcome.changed,
            "setBuildingAssist applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_building_assist_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/buyLabor —— 费用不足/手数非法时按参考实现返回空 delta（200）。
    pub(crate) fn buy_labor_response(
        &mut self,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
    ) -> ShardResult {
        let outcome = dtnext_rules::labor::buy_labor_at(
            &mut self.player, self.package.as_deref(), now, buy_count, cost_ap,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            ap_spent = outcome.ap_spent,
            diamond_spent = outcome.diamond_spent,
            labor_gained = outcome.labor_gained,
            labor_value = outcome.labor_value,
            "buyLabor"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::buy_labor_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setPrivateDormOwner —— 未知宿舍/缺 id 时返回空 delta（200）。
    pub(crate) fn set_private_dorm_owner_response(
        &mut self,
        slot_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_private_dorm_owner(&mut self.player, slot_id, char_inst_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            char_inst_id = char_inst_id,
            changed = outcome.changed,
            reject = ?outcome.reject,
            "setPrivateDormOwner"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_private_dorm_owner_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/cleanRoomSlot —— 未知槽位时返回空 delta（200）。
    pub(crate) fn clean_room_slot_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::clean_room_slot(&mut self.player, package, now, room_slot_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = room_slot_id,
            changed = outcome.changed,
            reject = ?outcome.reject,
            "cleanRoomSlot"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::clean_room_slot_body(part.as_bytes())),
            gzip: false,
        })
    }

    fn accrue_before_building_action(&mut self, ts: i64) -> Result<bool, RuleError> {
        let package = self.package.as_deref();
        let timed = package.is_some() && dtnext_rules::accrue::building_clock(&mut self.player).is_some();
        if timed {
            dtnext_rules::accrue::accrue_building_outputs_to(&mut self.player, package, ts)?;
        }
        Ok(timed)
    }

    fn accrue_before_trade(&mut self, trading: &TradingConstants, ts: i64) -> Result<(), RuleError> {
        if !self.accrue_before_building_action(ts)? {
            dtnext_rules::accrue_trading_with_package(&mut self.player, trading, self.package.as_deref(), ts)?;
        }
        Ok(())
    }

    fn refresh_manufacture_action(
        &mut self,
        formulas: &HashMap<String, ManufactFormula>,
        slots: &[String],
        now: i64,
    ) -> Result<(), RuleError> {
        dtnext_rules::recompute_char_scales_at(&mut self.player, self.package.as_deref(), now)?;
        for slot in slots {
            if let Some((next, _)) = crate::building::tick_manufacture(&mut self.player, formulas, slot, now)
                .map_err(|error| RuleError::internal(error.to_string()))?
            {
                self.player.set_i64(&["building", "rooms", "MANUFACTURE", slot, "completeWorkTime"], next)?;
            }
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

    /// 模块 #2：/building/visitBuilding 的规则处理（返回完整响应体）。
    pub(crate) fn visit_building_response(
        &mut self,
        now: i64,
        friend_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::visit_building(&mut self.player, package, now, friend_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            credited = outcome.credited,
            social_point = outcome.social_point,
            "visitBuilding"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::visit_building_body(part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn clue_response(
        &mut self,
        now: i64,
        op: &ClueOp,
        clue: &ClueConstants,
    ) -> ShardResult {
        self.accrue_before_building_action(now)?;
        let now = now.max(dtnext_rules::accrue::building_clock(&mut self.player).unwrap_or(now));
        let package = self.package.clone();
        match op {
            ClueOp::Daily => {
                let outcome = dtnext_rules::get_daily_clue(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    granted = outcome.granted,
                    faction = %outcome.faction,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "getDailyClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_daily_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Send { clue_id, friend_id } => {
                let outcome = dtnext_rules::send_clue(
                    &mut self.player,
                    clue,
                    package.as_deref(),
                    clue_id,
                    friend_id,
                    now,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    sent = outcome.sent,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "sendClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::SendAuto => {
                let outcome = dtnext_rules::send_clue_auto(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(sent = outcome.sent, clue = %outcome.clue_id, "sendClueAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_auto_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Receive { clue_ids } => {
                let outcome = dtnext_rules::receive_clue_to_stock(&mut self.player, clue, clue_ids)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    received = outcome.received,
                    social_point = outcome.social_point,
                    "receiveClueToStock"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::receive_clue_to_stock_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoard { clue_id } => {
                let outcome = dtnext_rules::put_clue_to_the_board(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoardAuto => {
                let outcome = dtnext_rules::put_clue_to_the_board_auto(&mut self.player)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoardAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_auto_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::TakeBoard { ty } => {
                let outcome = dtnext_rules::take_clue_from_board(&mut self.player, ty)
                    .map_err(ShardError::from)?;
                tracing::info!(changed = outcome.changed, board = %ty, "takeClueFromBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::take_clue_from_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteOwn { clue_id } => {
                let outcome = dtnext_rules::delete_own_clue(&mut self.player, clue, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    deleted = outcome.deleted,
                    social_point = outcome.social_point,
                    "deleteOwnClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_own_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteReceive { clue_id } => {
                let outcome = dtnext_rules::delete_receive_clue(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(deleted = outcome.deleted, "deleteReceiveClue");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_receive_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Box => {
                let outcome = dtnext_rules::get_clue_box(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                let boxed = serde_json::to_vec(&outcome.boxed).unwrap_or_else(|_| b"[]".to_vec());
                tracing::info!(
                    clues = outcome.boxed.len(),
                    purged = outcome.purged,
                    "getClueBox"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_clue_box_body(&boxed, part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::MeetingReward => {
                let outcome = dtnext_rules::get_meetingroom_reward(&mut self.player)
                    .map_err(ShardError::from)?;
                let rewards = if outcome.granted > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.granted,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(granted = outcome.granted, "getMeetingroomReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_meetingroom_reward_body(
                        &rewards,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::BoardContent => {
                let board = dtnext_rules::get_message_board_content(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    weekly_visit = board.weekly_visit,
                    last_week_visit = board.last_week_visit,
                    last_week_sp_reward = board.last_week_sp_reward,
                    "getMessageBoardContent"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_message_board_content_body(
                        &serde_json::to_vec(&board.this_week).expect("JSON visitors"),
                        &serde_json::to_vec(&board.last_week).expect("JSON visitors"),
                        board.today_visit,
                        board.weekly_visit,
                        board.last_week_visit,
                        board.last_week_sp_reward,
                        board.last_show_ts,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::ConfirmBoardReward => {
                let outcome = dtnext_rules::confirm_message_board_reward(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                let reward = if outcome.reward > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.reward,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(reward = outcome.reward, "confirmMessageBoardReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::confirm_message_board_reward_body(
                        &reward,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::StartInfoShare => {
                dtnext_rules::start_info_share(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                tracing::info!("startInfoShare");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::start_info_share_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::InfoShareReward { friend_count } => {
                // 访客列表由 reactor 侧（好友图）拼；这里只回 delta 内层片段。
                let outcome = dtnext_rules::get_info_share_reward(
                    &mut self.player,
                    package.as_deref(),
                    now,
                    *friend_count,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    friend_count = outcome.friend_count,
                    credit_per_visit = outcome.credit_per_visit,
                    search_credit = outcome.search_credit,
                    "getInfoShareReward"
                );
                Ok(ShardReply {
                    bytes: Bytes::from(self.take_delta_part()),
                    gzip: false,
                })
            }
        }
    }

    /// 模块 #2：/building/changeManufactureSolution →
    /// 先结算当前方案已产出，再切到目标配方；响应 {"change":false,<delta inner>}（对齐参考实现 res.send({change, ...player.delta})）。
    pub(crate) fn change_manufacture_solution_response(
        &mut self,
        formulas: &HashMap<String, dtnext_rules::ManufactFormula>,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
        input_capacity: i64,
        ts: i64,
    ) -> std::result::Result<ShardReply, RuleError> {
        let package = self.package.as_deref();
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, ts,
            |state| dtnext_rules::change_manufacture_solution(
                state, formulas, room_slot_id, target_formula_id, solution_count, input_capacity, ts,
            ),
            |outcome| outcome.accepted,
        )?;
        if outcome.accepted && dtnext_rules::accrue::building_clock(&mut self.player).is_some() {
            self.refresh_manufacture_action(formulas, &[room_slot_id.to_owned()], ts)?;
        }
        tracing::info!(
            room = room_slot_id,
            target = target_formula_id,
            found = outcome.found,
            accepted = outcome.accepted,
            settled = outcome.settled,
            "changeManufactureSolution applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_manufacture_solution_body(
                false,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeRoom → 升级房间，响应 {playerDataDelta}。
    pub(crate) fn upgrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| dtnext_rules::upgrade_room(state, package, now, room_slot_id, target_level),
            |outcome| outcome.upgraded,
        )?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                target = target_level,
                reject = ?reject,
                "upgradeRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeRoom → 完成建造/升级，响应 {playerDataDelta}（HTTP 202）。
    pub(crate) fn complete_upgrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| dtnext_rules::construction::complete_upgrade_room_targeted(
                state, package, room_slot_id, target_level, now,
            ),
            |outcome| !outcome.completed.is_empty(),
        )?;
        tracing::info!(
            completed = outcome.completed.len(),
            event_building = outcome.event_building,
            "completeUpgradeRoom applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/degradeRoom → 降级房间，响应 {playerDataDelta}。
    pub(crate) fn degrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| dtnext_rules::degrade_room(state, package, room_slot_id),
            |outcome| outcome.degraded,
        )?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                reject = ?reject,
                "degradeRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::degrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/buildRoom → 建造房间，响应 {playerDataDelta}。
    pub(crate) fn build_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::apply_timed_change(
            &mut self.player, package, now,
            |state| dtnext_rules::build_room(state, package, room_slot_id, room_id, now),
            |outcome| outcome.built,
        )?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                reject = ?reject,
                "buildRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::build_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainIntimacy。
    pub(crate) fn gain_intimacy_response(
        &mut self,
        now: i64,
        basic_favor_per_day: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_intimacy(
            &mut self.player,
            char_inst_id,
            basic_favor_per_day,
        )
        .map_err(anyhow_to_shard)?;
        if outcome.applied {
            if let Some(package) = self.package.clone() {
                dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, now, 1)
                    .map_err(ShardError::from)?;
            }
        }
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            gain = outcome.gain,
            "gainIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_intimacy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAllIntimacy。
    pub(crate) fn gain_all_intimacy_response(&mut self, now: i64, basic_favor_per_day: i64) -> ShardResult {
        let outcome =
            dtnext_rules::intimacy::consume_all_intimacy(&mut self.player, basic_favor_per_day)
                .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(
                &mut self.player,
                &package,
                now,
                outcome
                    .normal
                    .saturating_add(outcome.assist)
                    .saturating_add(outcome.private_related),
            )
            .map_err(ShardError::from)?;
        }
        tracing::info!(
            normal = outcome.normal,
            assist = outcome.assist,
            "gainAllIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_all_intimacy_body(
                outcome.normal,
                outcome.assist,
                outcome.private_related,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAssistIntimacy。
    pub(crate) fn gain_assist_intimacy_response(
        &mut self,
        now: i64,
        max_favor: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_assist_intimacy_for(
            &mut self.player,
            char_inst_id,
            max_favor,
        )
        .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, now, outcome.assist)
                .map_err(ShardError::from)?;
        }
        tracing::info!(
            char = char_inst_id,
            assist = outcome.assist,
            "gainAssistIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_assist_intimacy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/confirmPrivateDormIntimacy（抬到上限）。
    pub(crate) fn confirm_private_dorm_intimacy_response(
        &mut self,
        char_inst_id: i64,
        max_favor: i64,
    ) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_private_dorm_intimacy(
            &mut self.player,
            char_inst_id,
            max_favor,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            "confirmPrivateDormIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_private_dorm_intimacy_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/getAssistReport（自身基建最近 4 个游戏日的副手报告）。
    ///
    /// 时间桶对齐官服抓包（tmp/off2/…/assistReport.json）：当天 04:00 日界起，连续 -1/-2/-3 天。
    /// 官服实测报告日内冻结：日内结算只累计进 `cur`，读端返回的都是**已结束**游戏日的桶
    /// （`boundary(now)` = 刚结束那一天的桶）。制造 `itemId→{count,time}`（time 为累计生产秒）、
    /// 贸易 `4001→{count,order}`、副手 `favorChange:[before,after]`；缺桶返回空对象/空数组（不伪造历史）。
    pub(crate) fn get_assist_report_response(&mut self, now: i64) -> ShardResult {
        // 官服 assistReport 的 favorChange 上限即 FavorTable.maxFavor（25570）。
        let reports = assist_report_read(&mut self.player, now, dtnext_rules::DEFAULT_MAX_FAVOR);
        let reports = serde_json::to_vec(&reports).unwrap_or_else(|_| b"[]".to_vec());
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_assist_report_body(&reports, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/getThumbnailUrl（无缩略图 → 空数组）。
    pub(crate) fn get_thumbnail_url_response(&mut self) -> ShardResult {
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_thumbnail_url_body(b"[]", part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeDiyLevel（刷 event.building，不扣费）。
    pub(crate) fn upgrade_diy_level_response(&mut self, now: i64) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_diy_level(&mut self.player, now).map_err(anyhow_to_shard)?;
        tracing::info!(
            changed = outcome.changed,
            event_building = outcome.event_building,
            "upgradeDiyLevel"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_diy_level_body(part.as_bytes())),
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

    /// 模块 #2：/building/workshopDecomposition。
    pub(crate) fn workshop_decomposition_response(
        &mut self,
        furni_id: &str,
        times: i64,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::decompose_furniture(&mut self.player, furniture, furni_id, times)
                .map_err(anyhow_to_shard)?;
        tracing::info!(
            furni = furni_id,
            times,
            applied = outcome.applied,
            product = %outcome.product_id,
            count = outcome.product_count,
            "workshopDecomposition"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::workshop_decomposition_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changePresetName。
    pub(crate) fn change_preset_name_response(
        &mut self,
        slot_id: Option<&str>,
        name: Option<&str>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_preset_name(&mut self.player, slot_id, name)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            name = outcome.name,
            applied = outcome.applied,
            "changePresetName"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_preset_name_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/saveDiyPresetSolution。
    pub(crate) fn save_diy_preset_solution_response(
        &mut self,
        name: Option<&str>,
        solution_id: Option<i64>,
        solution: &serde_json::Value,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome = dtnext_rules::save_diy_preset_solution(
            &mut self.player,
            furniture,
            name,
            solution_id,
            solution,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            key = outcome.key,
            applied = outcome.applied,
            unknown = outcome.unknown_furniture.len(),
            invalid = outcome.invalid,
            "saveDiyPresetSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::save_diy_preset_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeDiySolution。
    pub(crate) fn change_diy_solution_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        solution: &serde_json::Value,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome = dtnext_rules::diy::change_diy_solution_at(
            &mut self.player,
            furniture,
            room_slot_id,
            solution,
            self.package.as_deref(),
            now,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            comfort = outcome.comfort,
            "changeDiySolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_diy_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editLockQueue。
    pub(crate) fn edit_lock_queue_response(
        &mut self,
        lock_pos: Option<&serde_json::Value>,
        slot_id: Option<&str>,
        locked: Option<bool>,
    ) -> ShardResult {
        let outcome = dtnext_rules::edit_lock_queue(&mut self.player, lock_pos, slot_id, locked)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            updated = outcome.updated,
            "editLockQueue"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_lock_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/accelerateSolution。
    pub(crate) fn accelerate_solution_response(
        &mut self,
        now: i64,
        slot_id: &str,
        cost: Option<i64>,
        formulas: &HashMap<String, ManufactFormula>,
        reduce_time_unit: i64,
    ) -> ShardResult {
        let timed = self.accrue_before_building_action(now)?;
        let outcome = dtnext_rules::accelerate_solution(&mut self.player, formulas, slot_id, cost, reduce_time_unit, now)?;
        if timed && outcome.applied {
            self.refresh_manufacture_action(formulas, &[slot_id.to_owned()], now)?;
        }
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            drones = outcome.drone_cost,
            produced = outcome.produced,
            remain = outcome.remain,
            "accelerateSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::accelerate_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeSpecialization（规则拒绝时返回空 delta，状态不变）。
    pub(crate) fn upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        instant: bool,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => {
                let request = dtnext_rules::UpgradeRequest {
                    char_inst_id,
                    skill_index,
                    target_level: None,
                };
                dtnext_rules::upgrade_specialization(
                    &mut self.player,
                    package,
                    now,
                    &request,
                    instant,
                )
                .map_err(ShardError::from)?
            }
            None => dtnext_rules::SpecUpgradeOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecUpgradeOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            target_level = outcome.target_level,
            instant = outcome.instant,
            complete_time = outcome.complete_time,
            "upgradeSpecialization"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_specialization_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeSpecialization（规则拒绝时返回空 delta）。
    pub(crate) fn complete_upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => dtnext_rules::complete_upgrade_specialization(
                &mut self.player,
                package,
                now,
                char_inst_id,
                target_skill,
            )
            .map_err(ShardError::from)?,
            None => dtnext_rules::SpecCompleteOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecCompleteOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            settled_level = outcome.settled_level,
            wisdom_points = outcome.wisdom_points,
            "completeUpgradeSpecialization"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_specialization_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
}
