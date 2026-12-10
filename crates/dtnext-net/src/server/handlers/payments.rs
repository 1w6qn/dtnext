use super::*;
use crate::bindings::PlayerResponse;
use dtnext_contract::request;
use dtnext_shard::player_ops::pay::{
    PayConfirmOrder, PayCreateOrder, PayGetUnconfirmedOrderIdList,
};

pub(crate) async fn get_unconfirmed(
    ctx: PostContext<'_>,
    _: request::PayGetUnconfirmedOrderIdListRequest,
) -> PlayerResponse {
    ctx.player().execute(PayGetUnconfirmedOrderIdList {}).await
}
pub(crate) async fn confirm_order(
    ctx: PostContext<'_>,
    req: request::PayConfirmOrderRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(PayConfirmOrder {
            order_id: req.order_id,
        })
        .await
}
pub(crate) async fn create_order(
    ctx: PostContext<'_>,
    req: request::PayCreateOrderRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    match (req.channel, req.request_id) {
        (Some(channel), Some(request_id)) => {
            return external_pay::create_native(
                &ctx.state,
                now,
                &ctx.uid,
                ctx.external_headers.as_ref().expect("payment headers"),
                req.store_id,
                req.good_id,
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
            store_id: req.store_id,
            good_id: req.good_id,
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
    external_pay::authenticated(
        &ctx.state,
        ctx.clock.server_time_seconds(),
        &ctx.uid,
        ctx.external_headers.as_ref().expect("payment headers"),
        &body,
        true,
    )
    .await
}

pub(crate) async fn external_status(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    external_pay::authenticated(
        &ctx.state,
        ctx.clock.server_time_seconds(),
        &ctx.uid,
        ctx.external_headers.as_ref().expect("payment headers"),
        &body,
        false,
    )
    .await
}

pub(crate) async fn notify_wechat(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    external_pay::notification(
        &ctx.state,
        ctx.clock.server_time_seconds(),
        "wechat",
        ctx.external_headers.as_ref().expect("payment headers"),
        &body,
    )
    .await
}

pub(crate) async fn notify_alipay(ctx: PostContext<'_>, body: Bytes) -> PlayerResponse {
    external_pay::notification(
        &ctx.state,
        ctx.clock.server_time_seconds(),
        "alipay",
        ctx.external_headers.as_ref().expect("payment headers"),
        &body,
    )
    .await
}
