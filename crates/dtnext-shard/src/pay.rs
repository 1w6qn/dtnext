//! 支付订单：旧文件导入、持久化订单行与玩家支付端点。

use super::*;
use crate::persist::OP_PAY_CONFIRM;

pub(super) const PAY_ORDERS_KEY: &str = "pay:orders";
const PAY_IMPORTED_KEY: &str = "pay:imported";

impl ShardWorker {
    /// 读支付订单行（"pay:orders"）：缺行 = 空；无状态库 = 空（端点降级为不接单）。
    fn pay_orders_load(&self) -> Result<Vec<dtnext_rules::PayOrder>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(Vec::new());
        };
        let Some(bytes) = store.aux_get(PAY_ORDERS_KEY).map_err(anyhow_to_shard)? else {
            return Ok(Vec::new());
        };
        serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes)
            .map_err(|err| ShardError::internal(format!("decode pay orders row: {err}")))
    }

    /// 写支付订单行（整行覆盖并立即 fsync；订单没有 WAL 重放兜底）。
    fn pay_orders_save(&self, orders: &[dtnext_rules::PayOrder]) -> Result<(), ShardError> {
        let bytes = serde_json::to_vec(orders)
            .map_err(|err| ShardError::internal(format!("encode pay orders row: {err}")))?;
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("支付订单存储需要分片持久化"));
        };
        store
            .aux_set(PAY_ORDERS_KEY, &bytes)
            .map_err(anyhow_to_shard)
    }

    /// 把旧订单文件（data/pay/orders.json）一次性导入状态库；置标记后不再探测。
    pub(super) fn import_legacy_pay_orders(&self, path: Option<&std::path::Path>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.aux_get(PAY_IMPORTED_KEY) {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read pay import marker failed; skipping import");
                return;
            }
        }
        // 已有订单行说明此前导入已落库（只是标记没写成）：信任现有行，不覆盖。
        match store.aux_get(PAY_ORDERS_KEY) {
            Ok(Some(_)) => {
                if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                    tracing::warn!(error = %err, "write pay import marker failed");
                }
                return;
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read pay orders row failed; skipping import");
                return;
            }
        }
        let Some(path) = path else {
            if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write pay import marker failed");
            }
            return;
        };
        if !path.exists() {
            if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write pay import marker failed");
            }
            return;
        }
        let orders = match std::fs::read(path) {
            Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Vec::new(),
            Ok(bytes) => match serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes) {
                Ok(orders) => orders,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "parse legacy pay orders failed; leaving file");
                    return;
                }
            },
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read legacy pay orders failed");
                return;
            }
        };
        let bytes = match serde_json::to_vec(&orders) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(error = %err, "encode legacy pay orders failed");
                return;
            }
        };
        if let Err(err) = store.aux_set(PAY_ORDERS_KEY, &bytes) {
            tracing::warn!(error = %err, "import legacy pay orders failed");
            return;
        }
        if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
            tracing::warn!(error = %err, "write pay import marker failed");
        }
        tracing::info!(
            path = %path.display(),
            imported = orders.len(),
            "imported legacy pay orders into state database"
        );
    }

    /// 模块 #24：/pay/getUnconfirmedOrderIdList（只读；不记 WAL）。
    pub(super) fn pay_get_unconfirmed_order_id_list(
        &mut self,
        uid: &str,
        _now: i64,
    ) -> ShardResult {
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let ids = match self.pay_orders_load() {
            Ok(orders) => dtnext_rules::pay_unconfirmed_order_ids(&orders, uid_num),
            Err(err) => {
                tracing::warn!(error = ?err, "pay orders load failed");
                Vec::new()
            }
        };
        let part = self.tower_part(uid);
        let list = serde_json::to_vec(&ids).unwrap_or_default();
        tracing::info!(
            uid = uid_num,
            count = ids.len(),
            "pay getUnconfirmedOrderIdList"
        );
        Self::tower_bytes(response::pay_get_unconfirmed_order_id_list_body(
            &list,
            part.as_bytes(),
        ))
    }

    /// 模块 #24：/pay/createOrder（只写订单行，不记 WAL）。
    pub(super) fn pay_create_order(
        &mut self,
        uid: &str,
        now: i64,
        store_id: i64,
        good_id: &str,
    ) -> ShardResult {
        let pay = self.resources.pay.clone();
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let default_pay = dtnext_rules::PayTables::default();
        if self.store.is_none() {
            // 没有状态库就没有 durable 订单行：不接单，避免"下单成功但永远无法确认"。
            let part = self.tower_part(uid);
            tracing::info!(
                uid = uid_num,
                store_id,
                good_id,
                "pay createOrder without state store; rejected"
            );
            return Self::tower_bytes(response::pay_create_order_body(
                1,
                b"\"\"",
                b"\"\"",
                0,
                part.as_bytes(),
            ));
        }
        let mut orders = self.pay_orders_load()?;
        let outcome = dtnext_rules::pay_create_order(
            pay.as_deref().unwrap_or(&default_pay),
            uid_num,
            store_id,
            good_id,
            now,
            &mut orders,
        );
        if outcome.accepted {
            if let Err(err) = self.pay_orders_save(&orders) {
                tracing::warn!(error = ?err, "pay orders save failed");
            }
        }
        let part = self.tower_part(uid);
        let result = if outcome.accepted { 0 } else { 1 };
        let order_id = if outcome.accepted {
            serde_json::to_vec(&outcome.order_id).unwrap_or_default()
        } else {
            b"\"\"".to_vec()
        };
        let extension = if outcome.accepted {
            serde_json::to_vec(outcome.extension.as_deref().unwrap_or_default()).unwrap_or_default()
        } else {
            b"\"\"".to_vec()
        };
        tracing::info!(
            uid = uid_num,
            store_id,
            good_id,
            accepted = outcome.accepted,
            "pay createOrder"
        );
        Self::tower_bytes(response::pay_create_order_body(
            result,
            &order_id,
            &extension,
            0,
            part.as_bytes(),
        ))
    }

    /// 模块 #24：/pay/confirmOrder（发货成功才记 WAL op=191 并更新订单行）。
    pub(super) fn pay_confirm_order(&mut self, uid: &str, now: i64, order_id: &str) -> ShardResult {
        let pay = self.resources.pay.clone();
        let shop = self.resources.shop.clone();
        let package = self.resources.package.clone();
        // 私服免支付（fake）模式改为配置门控：默认 shop_free_cash=false 走 real 模式
        // （只认已支付订单），配置开启时保留免支付便利；异常礼包仍由 buy_cash_good
        // 的 fail-closed 校验拦截（CS_6 等不可售）。先复制出来，避免与 player_mut 借用冲突。
        let fake_mode = self.shop_free_cash;
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let default_pay = dtnext_rules::PayTables::default();
        let default_shop = dtnext_rules::ShopTables::default();
        let mut orders = self.pay_orders_load()?;
        let existing = orders
            .iter()
            .find(|order| order.order_id == order_id)
            .cloned();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome = dtnext_rules::pay_confirm_order(
                &mut player.player,
                package.as_deref(),
                now,
                pay.as_deref().unwrap_or(&default_pay),
                shop.as_deref().unwrap_or(&default_shop),
                &mut orders,
                uid_num,
                order_id,
                fake_mode,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        if outcome.result == 0 {
            if let Some(order) = existing.as_ref() {
                let payload = serde_json::to_vec(&serde_json::json!({
                    "orderId": order.order_id,
                    "goodId": order.good_id,
                    "storeId": order.store_id,
                    "amount": order.amount,
                    "productName": order.product_name,
                }))
                .unwrap_or_default();
                self.log_record(now, uid, OP_PAY_CONFIRM, &payload);
                if let Err(err) = self.pay_orders_save(&orders) {
                    tracing::warn!(error = ?err, "pay orders save failed");
                }
            }
        }
        let items: Vec<serde_json::Value> =
            outcome.items.iter().map(|item| item.to_json()).collect();
        let receive_items = serde_json::to_vec(&serde_json::json!({
            "items": items,
            "checkInItems": [],
        }))
        .unwrap_or_default();
        let good_id = serde_json::to_vec(&outcome.good_id).unwrap_or_default();
        tracing::info!(
            order_id,
            result = outcome.result,
            items = outcome.items.len(),
            "pay confirmOrder"
        );
        Self::tower_bytes(response::pay_confirm_order_body(
            outcome.result,
            &good_id,
            &receive_items,
            part.as_bytes(),
        ))
    }
}
