pub(crate) mod gateway;

use crate::server::*;
use crate::server::bindings::PlayerResponse;
use dtnext_contract::{encode::PayCreateVersion, request};
use dtnext_shard::player_ops::pay::{self, PayCreateOrder};

crate::server::bindings::forward_commands! {
    payments;
    [pay] {
        get_unconfirmed as PayGetUnconfirmedOrderIdList,
        confirm_order as PayConfirmOrder,
    }
}

pub(crate) async fn poll_unconfirmed_orders(
    ctx: PostContext<'_>,
    _: request::PayPollUnconfirmedOrdersRequest,
) -> PlayerResponse {
    let platform = gateway::poll(ctx.state, &ctx.uid, ctx.now).await;
    ctx.player().execute(pay::PayPollUnconfirmedOrders { platform }).await
}

pub(crate) async fn create_order(
    ctx: PostContext<'_>,
    req: request::PayCreateOrderRequest,
) -> PlayerResponse {
    create(ctx, PayCreateVersion::V1, req.store_id, req.good_id, req.channel, req.request_id).await
}

pub(crate) async fn create_order_v2(
    ctx: PostContext<'_>,
    req: request::PayCreateOrderV2Request,
) -> PlayerResponse {
    create(ctx, PayCreateVersion::V2, req.store_id, req.good_id, req.channel, req.request_id).await
}

async fn create(
    ctx: PostContext<'_>,
    version: PayCreateVersion,
    store_id: i64,
    good_id: String,
    channel: Option<String>,
    request_id: Option<String>,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    match (channel, request_id) {
        (Some(channel), Some(request_id)) => {
            return gateway::create_native(
                ctx.state,
                now,
                &ctx.uid,
                ctx.headers,
                version,
                store_id,
                good_id,
                channel,
                request_id,
            )
            .await;
        }
        (None, None) => {}
        _ => return bad_request(),
    }

    player
        .execute(PayCreateOrder {
            version,
            store_id,
            good_id,
        })
        .await
}

pub(crate) async fn appstore_unavailable(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    json_status(
        StatusCode::SERVICE_UNAVAILABLE,
        dtnext_contract::errors::body_with_msg(
            dtnext_contract::errors::SHARD_ERROR,
            "本机服务不支持 App Store 支付",
        ),
    )
}

pub(crate) async fn external_create(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    gateway::authenticated(
        ctx.state,
        ctx.now,
        &ctx.uid,
        ctx.headers,
        &body,
        true,
    )
    .await
}

pub(crate) async fn external_status(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    gateway::authenticated(
        ctx.state,
        ctx.now,
        &ctx.uid,
        ctx.headers,
        &body,
        false,
    )
    .await
}

pub(crate) async fn notify_wechat(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    gateway::notification(
        ctx.state,
        ctx.now,
        "wechat",
        ctx.headers,
        &body,
    )
    .await
}

pub(crate) async fn notify_alipay(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    gateway::notification(
        ctx.state,
        ctx.now,
        "alipay",
        ctx.headers,
        &body,
    )
    .await
}
