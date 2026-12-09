use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        external_headers,
        ..
    } = ctx;
    match handler {
        Handler::PayExternalCreate | Handler::PayExternalStatus => {
            Ok(external_pay::authenticated(
                &state, clock.server_time_seconds(), &uid,
                external_headers.as_ref().expect("external headers"), &body,
                handler == Handler::PayExternalCreate,
            ).await)
        }
        Handler::PayExternalNotifyWechat | Handler::PayExternalNotifyAlipay => {
            let channel = if handler == Handler::PayExternalNotifyWechat { "wechat" } else { "alipay" };
            Ok(external_pay::notification(
                &state, clock.server_time_seconds(), channel,
                external_headers.as_ref().expect("external headers"), &body,
            ).await)
        }
        Handler::PayGetUnconfirmedOrderIdList => {
            let Some(_req) =
                dtnext_contract::request::PayGetUnconfirmedOrderIdListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::PayGetUnconfirmedOrderIdList {
                    uid: uid_for_shard,
                    now: clock.server_time_seconds(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayCreateOrder => {
            let Some(req) = dtnext_contract::request::PayCreateOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            match (req.channel, req.request_id) {
                (Some(channel), Some(request_id)) => {
                    return Ok(external_pay::create_native(
                        &state, now, &uid,
                        external_headers.as_ref().expect("payment headers"),
                        req.store_id, req.good_id, channel, request_id,
                    ).await);
                }
                (None, None) => {}
                _ => return Ok(bad_request()),
            }
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PayCreateOrder {
                uid: uid_for_shard,
                now,
                store_id: req.store_id,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayConfirmOrder => {
            let Some(req) = dtnext_contract::request::PayConfirmOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PayConfirmOrder {
                uid: uid_for_shard,
                now,
                order_id: req.order_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayCreateOrderAppstore
        | Handler::PayConfirmOrderAppstore
        | Handler::PayConfirmOrderAppstoreNew => {
            // The native confirmation DTO uses status, not result. Don't return a
            // success envelope when there is no provider to verify the receipt.
            Ok(json_status(
                StatusCode::SERVICE_UNAVAILABLE,
                dtnext_contract::errors::body_with_msg(
                    dtnext_contract::errors::SHARD_ERROR,
                    "本机服务不支持 App Store 支付",
                ),
            ))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
