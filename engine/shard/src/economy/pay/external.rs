mod checkout;

use super::ExternalPayCommand;
use crate::{ShardError, ShardReply, ShardResult, ShardWorker};
use checkout::Checkout;
use dtnext_rules::pay::{STATUS_CREATED, STATUS_PAID};
use dtnext_rules::{PayOrder, RuleError};

pub struct PaymentNotice {
    pub order_id: String,
    pub channel: String,
    pub merchant: String,
    pub transaction_id: String,
    pub cents: i64,
}

impl ShardWorker {
    pub(crate) fn external_pay(&mut self, now: i64, command: ExternalPayCommand) -> ShardResult {
        let mut orders = self.pay_orders_load()?;
        let index = match command {
            ExternalPayCommand::Create {
                uid,
                store_id,
                good_id,
                configured_cents,
                order_id,
                checkout_now,
                external,
            } => {
                let checkout = Checkout {
                    uid,
                    store_id,
                    good_id,
                    configured_cents,
                    order_id,
                    checkout_now,
                    external,
                };
                let index = checkout.create(self, now, &mut orders)?;
                return order_reply(&orders[index]);
            }
            ExternalPayCommand::Lookup { uid, order_id } => lookup(&orders, &uid, &order_id)?,
            ExternalPayCommand::Paid {
                order_id,
                channel,
                merchant,
                transaction_id,
                cents,
            } => {
                let notice = PaymentNotice {
                    order_id,
                    channel,
                    merchant,
                    transaction_id,
                    cents,
                };
                let (index, changed) = notice.apply(&mut orders)?;
                if changed {
                    // 支付事实独立持久化。发货暂时失败时保持已付款，供对账重试。
                    self.pay_orders_save(&orders[index].uid.to_string(), &orders)?;
                }
                index
            }
        };
        self.external_pay_try_deliver(now, &mut orders, index);
        order_reply(&orders[index])
    }
}

fn order_reply(order: &PayOrder) -> ShardResult {
    let data = serde_json::to_vec(order)
        .map_err(|err| ShardError::internal(format!("encode external order: {err}")))?;
    Ok(ShardReply::plain(data))
}

fn lookup(orders: &[PayOrder], uid: &str, order_id: &str) -> ShardResult<usize> {
    orders
        .iter()
        .position(|order| {
            order.order_id == order_id && order.uid.to_string() == uid && order.external.is_some()
        })
        .ok_or_else(|| ShardError::from(RuleError::bad_request("外部订单不存在")))
}

impl PaymentNotice {
    pub(super) fn apply(self, orders: &mut [PayOrder]) -> ShardResult<(usize, bool)> {
        let index = orders
            .iter()
            .position(|order| order.order_id == self.order_id)
            .ok_or_else(|| RuleError::bad_request("外部订单不存在"))?;
        let order = &orders[index];
        let expected = order
            .external
            .as_ref()
            .filter(|e| e.channel == self.channel && e.merchant == self.merchant)
            .filter(|e| {
                e.transaction_id
                    .as_ref()
                    .is_none_or(|id| id == &self.transaction_id)
            })
            .filter(|_| self.cents > 0 && self.cents == order.amount)
            .filter(|_| !self.transaction_id.is_empty() && self.transaction_id.len() <= 64)
            .ok_or_else(|| RuleError::bad_request("付款与订单不一致"))?;
        if expected.transaction_id.is_some() {
            return Ok((index, false));
        }
        if order.status != STATUS_CREATED || self.transaction_used(orders, index) {
            return Err(RuleError::bad_request("外部交易已使用或订单状态不符").into());
        }

        let order = &mut orders[index];
        order
            .external
            .as_mut()
            .expect("verified external order")
            .transaction_id = Some(self.transaction_id);
        order.status = STATUS_PAID.to_string();
        Ok((index, true))
    }

    fn transaction_used(&self, orders: &[PayOrder], index: usize) -> bool {
        orders.iter().enumerate().any(|(i, order)| {
            i != index
                && order.external.as_ref().is_some_and(|e| {
                    e.channel == self.channel
                        && e.merchant == self.merchant
                        && e.transaction_id.as_ref() == Some(&self.transaction_id)
                })
        })
    }
}
