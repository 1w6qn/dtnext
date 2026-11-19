//! 支付确认 WAL 的重放。

use super::{record_payload, Context};
use crate::pay::PAY_ORDERS_KEY;
use crate::persist::Record;
use dtnext_state::PlayerState;
use dtnext_store::Store as PlayerDb;

impl Context<'_> {
    pub(super) fn apply_pay_confirm(
        &self,
        db: &PlayerDb,
        state: &mut PlayerState,
        record: &Record,
    ) {
        let Some(payload) = record_payload(record) else {
            return;
        };
        let order_id = payload
            .get("orderId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let good_id = payload
            .get("goodId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let store_id = payload
            .get("storeId")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let amount = payload
            .get("amount")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let product_name = payload
            .get("productName")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let Some(shop) = self.shop else {
            return;
        };
        let mut orders = match db.aux_get(PAY_ORDERS_KEY) {
            Ok(Some(bytes)) => {
                match serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes) {
                    Ok(orders) => orders,
                    Err(err) => {
                        tracing::warn!(error = %err, "replay pay orders decode failed");
                        return;
                    }
                }
            }
            Ok(None) => Vec::new(),
            Err(err) => {
                tracing::warn!(error = %err, "replay pay orders load failed");
                return;
            }
        };
        match dtnext_rules::pay_replay_confirm(
            state,
            self.package.map(|value| &**value),
            record.ts,
            shop,
            &mut orders,
            order_id,
            good_id,
            store_id,
            amount,
            product_name,
        ) {
            Ok(outcome) => {
                if outcome.result == 0 {
                    match serde_json::to_vec(&orders) {
                        Ok(bytes) => {
                            if let Err(err) = db.aux_set_durable(PAY_ORDERS_KEY, &bytes) {
                                tracing::warn!(error = %err, "replay pay orders save failed");
                            }
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "replay pay orders encode failed");
                        }
                    }
                } else {
                    tracing::warn!(
                        seq = record.seq,
                        order_id,
                        good_id,
                        "replay pay confirm delivery rejected"
                    );
                }
            }
            Err(err) => tracing::warn!(
                seq = record.seq,
                order_id,
                error = %err,
                "replay pay confirm failed"
            ),
        }
    }
}
