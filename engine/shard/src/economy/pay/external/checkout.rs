use crate::economy::pay::canonical_pay_uid;
use crate::{anyhow_to_shard, ShardError, ShardResult, ShardWorker};
use dtnext_data::Package;
use dtnext_rules::pay::{ExternalPayOrder, STATUS_CREATED, STATUS_PAID};
use dtnext_rules::{PayOrder, PayTables, RuleError};

pub(super) struct Checkout {
    pub(super) uid: String,
    pub(super) store_id: i64,
    pub(super) good_id: String,
    pub(super) configured_cents: Option<i64>,
    pub(super) order_id: String,
    pub(super) checkout_now: i64,
    pub(super) external: ExternalPayOrder,
}

impl Checkout {
    pub(super) fn create(
        self,
        worker: &mut ShardWorker,
        now: i64,
        orders: &mut Vec<PayOrder>,
    ) -> ShardResult<usize> {
        let uid = canonical_pay_uid(&self.uid)
            .ok_or_else(|| RuleError::bad_request("支付仅支持规范数字 UID"))?;
        if let Some(index) = self.previous_order(orders, uid)? {
            return Ok(index);
        }
        worker.require_purchase_allowed(&self.uid, &self.good_id, false)?;
        let cents = self
            .configured_cents
            .ok_or_else(|| RuleError::bad_request("商品未配置核价"))?;
        self.check_order_limits(orders, uid)?;

        let pay = worker
            .resources
            .pay
            .clone()
            .ok_or_else(|| ShardError::unavailable("支付商品表未加载"))?;
        let package = worker.resources.package.clone();
        let product = pay
            .product(self.store_id)
            .filter(|p| {
                p.on_sale
                    && p.price == cents
                    && p.price > 0
                    && p.product_id == self.good_id
                    && !p.name.trim().is_empty()
            })
            .ok_or_else(|| RuleError::bad_request("商品不可售或价格与核价表不符"))?;
        let order = PayOrder {
            order_id: self.order_id,
            uid,
            store_id: self.store_id,
            good_id: self.good_id,
            amount: cents,
            product_name: product.name.clone(),
            status: STATUS_CREATED.to_string(),
            created_at: self.checkout_now,
            delivered_at: None,
            external: Some(self.external),
            ..PayOrder::default()
        };
        worker.precheck_external_order(&self.uid, now, package.as_deref(), &pay, &order)?;
        orders.push(order);
        worker.pay_orders_save(&self.uid, orders)?;
        Ok(orders.len() - 1)
    }

    fn previous_order(&self, orders: &[PayOrder], uid: i64) -> ShardResult<Option<usize>> {
        let Some(index) = orders.iter().position(|order| {
            order.uid == uid
                && order
                    .external
                    .as_ref()
                    .is_some_and(|e| e.request_id == self.external.request_id)
        }) else {
            return Ok(None);
        };
        let order = &orders[index];
        if order.store_id != self.store_id
            || order.good_id != self.good_id
            || !order.external.as_ref().is_some_and(|prior| {
                prior.channel == self.external.channel && prior.merchant == self.external.merchant
            })
        {
            return Err(RuleError::bad_request("requestId 已用于不同订单").into());
        }
        Ok(Some(index))
    }

    fn check_order_limits(&self, orders: &[PayOrder], uid: i64) -> ShardResult<()> {
        if orders.iter().any(|order| order.order_id == self.order_id) {
            return Err(ShardError::internal("外部订单号冲突"));
        }
        if orders.iter().any(|order| {
            order.uid == uid
                && order.good_id == self.good_id
                && order.external.as_ref().is_some_and(|e| {
                    order.status == STATUS_PAID
                        || (order.status == STATUS_CREATED && e.expires_at > self.checkout_now)
                })
        }) {
            return Err(RuleError::bad_request("同一商品仍有未完成外部订单").into());
        }
        let unpaid = orders.iter().filter(|order| {
            order.uid == uid
                && order.status == STATUS_CREATED
                && order
                    .external
                    .as_ref()
                    .is_some_and(|e| e.expires_at > self.checkout_now)
        });
        if unpaid.count() >= 5 {
            return Err(RuleError::bad_request("未付款订单过多，请先完成或等待过期").into());
        }
        Ok(())
    }
}

impl ShardWorker {
    fn precheck_external_order(
        &mut self,
        uid: &str,
        now: i64,
        package: Option<&Package>,
        pay: &PayTables,
        order: &PayOrder,
    ) -> ShardResult<()> {
        // 预检使用同一发货规则，不能为已知无法发货的商品生成网关交易。
        let mut candidate = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut trial = order.clone();
        trial.status = STATUS_PAID.to_string();
        trial
            .external
            .as_mut()
            .expect("external trial order")
            .transaction_id = Some("PRECHECK".to_string());
        let outcome = dtnext_rules::pay_confirm_order(
            &mut candidate,
            package,
            now,
            Some(pay),
            &self.resources.shop,
            &mut trial,
            false,
        )?;
        if outcome.result != 0 {
            return Err(RuleError::bad_request("商品当前无法发货").into());
        }
        Ok(())
    }
}
