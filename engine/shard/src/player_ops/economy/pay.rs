pub use crate::economy::pay::{ExternalPayCommand, PaymentNotice, PlatformCheckout};

use crate::execution::PlayerTask;
use crate::{ShardDispatchError, ShardHandle, ShardResult};

impl ExternalPayCommand {
    /// 回调按订单号定位分片，订单记录在分片内提供付款账号。
    pub async fn try_execute(
        self,
        shard: &ShardHandle,
        now: i64,
    ) -> Result<ShardResult, ShardDispatchError> {
        shard
            .try_dispatch(|reply| {
                PlayerTask::new("ExternalPay", now, move |worker| {
                    let _ = reply.send(worker.external_pay(now, self));
                })
            })
            .await
    }
}

player_operation! {
    PayPlatformCheckouts { checkout_now: i64 }
    [Skip -> Vec<PlatformCheckout>] |worker, uid, _now| worker.pay_platform_checkouts(uid, checkout_now)
}

player_operation! { |uid, now|
    PayGetUnconfirmedOrderIdList {} [Ordinary] => pay_get_unconfirmed_order_id_list();
    PayPollUnconfirmedOrders { platform: Vec<PaymentNotice> } [Ordinary] => pay_poll_unconfirmed_orders(platform);
    PayCreateOrder { version: dtnext_contract::encode::PayCreateVersion, store_id: i64, good_id: String } [Ordinary] =>
        pay_create_order(version, store_id, &good_id);
    PayConfirmOrder { order_id: String } [Ordinary] => pay_confirm_order(&order_id);
}
