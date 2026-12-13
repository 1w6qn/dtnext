pub use crate::pay::ExternalPayCommand;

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
                PlayerTask::new(move |worker| {
                    let _ = reply.send(worker.external_pay(now, self));
                })
            })
            .await
    }
}

player_operation! {
    PayGetUnconfirmedOrderIdList {}
    [Ordinary] |worker, uid, now| worker.pay_get_unconfirmed_order_id_list(uid, now)
}

player_operation! {
    PayPollUnconfirmedOrders {}
    [Ordinary] |worker, uid, now| worker.pay_poll_unconfirmed_orders(uid, now)
}

player_operation! {
    PayCreateOrder { version: dtnext_contract::encode::PayCreateVersion, store_id: i64, good_id: String }
    [Ordinary] |worker, uid, now| worker.pay_create_order(uid, now, version, store_id, &good_id)
}

player_operation! {
    PayConfirmOrder { order_id: String }
    [Ordinary] |worker, uid, now| worker.pay_confirm_order(uid, now, &order_id)
}
