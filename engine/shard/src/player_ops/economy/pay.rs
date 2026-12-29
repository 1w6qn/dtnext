pub use crate::economy::pay::ExternalPayCommand;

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

player_operation! { |uid, now|
    PayGetUnconfirmedOrderIdList {} [Ordinary] => pay_get_unconfirmed_order_id_list();
    PayPollUnconfirmedOrders {} [Ordinary] => pay_poll_unconfirmed_orders();
    PayCreateOrder { version: dtnext_contract::encode::PayCreateVersion, store_id: i64, good_id: String } [Ordinary] =>
        pay_create_order(version, store_id, &good_id);
    PayConfirmOrder { order_id: String } [Ordinary] => pay_confirm_order(&order_id);
}
