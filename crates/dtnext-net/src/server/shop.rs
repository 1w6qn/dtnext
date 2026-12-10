use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::Handler;
use dtnext_clock::Clock;
use dtnext_shard::ShardRequest;

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) struct Context<'a> {
    pub(super) state: &'a ServerState,
    pub(super) uid: &'a String,
    pub(super) body: &'a Bytes,
    pub(super) clock: Clock,
    pub(super) status: u16,
}

async fn send_shop_list(
    state: &ServerState,
    uid: &str,
    clock: Clock,
    kind: &str,
    char_id_list: Option<Vec<String>>,
) -> Option<dtnext_shard::ShardResult> {
    let now = clock.server_time_seconds();
    let uid_for_shard = uid.to_owned();
    send_to_shard(state, uid, |reply| ShardRequest::ShopList {
        uid: uid_for_shard,
        now,
        kind: kind.to_owned(),
        char_id_list,
        reply,
    })
    .await
}

pub(super) async fn dispatch(
    handler: Handler,
    context: Context<'_>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Context {
        state,
        uid,
        body,
        clock,
        status,
    } = context;

    macro_rules! parse {
        ($request:ty) => {
            match <$request>::parse(body).ok() {
                Some(request) => request,
                None => return Ok(bad_request()),
            }
        };
    }

    let out = match handler {
        Handler::ShopLowGoodList => {
            let _ = parse!(dtnext_contract::request::GetLowGoodListRequest);
            send_shop_list(state, uid, clock, "low", None).await
        }
        Handler::ShopHighGoodList => {
            let _ = parse!(dtnext_contract::request::GetHighGoodListRequest);
            send_shop_list(state, uid, clock, "high", None).await
        }
        Handler::ShopClassicGoodList => {
            let _ = parse!(dtnext_contract::request::GetClassicGoodListRequest);
            send_shop_list(state, uid, clock, "classic", None).await
        }
        Handler::ShopExtraGoodList => {
            let _ = parse!(dtnext_contract::request::GetExtraGoodListRequest);
            send_shop_list(state, uid, clock, "extra", None).await
        }
        Handler::ShopLmtgsGoodList => {
            let _ = parse!(dtnext_contract::request::GetLMTGSGoodListRequest);
            send_shop_list(state, uid, clock, "lmtgs", None).await
        }
        Handler::ShopEpgsGoodList => {
            let _ = parse!(dtnext_contract::request::GetEPGSGoodListRequest);
            send_shop_list(state, uid, clock, "epgs", None).await
        }
        Handler::ShopRepGoodList => {
            let _ = parse!(dtnext_contract::request::GetREPGoodListRequest);
            send_shop_list(state, uid, clock, "rep", None).await
        }
        Handler::ShopSkinGoodList => {
            let request = parse!(dtnext_contract::request::GetSkinGoodListRequest);
            send_shop_list(state, uid, clock, "skin", request.char_id_list).await
        }
        Handler::ShopCashGoodList => {
            let _ = parse!(dtnext_contract::request::GetCashGoodListRequest);
            send_shop_list(state, uid, clock, "cash", None).await
        }
        Handler::ShopGpGoodList => {
            let _ = parse!(dtnext_contract::request::GetGPGoodListRequest);
            send_shop_list(state, uid, clock, "gp", None).await
        }
        Handler::ShopFurniGoodList => {
            let _ = parse!(dtnext_contract::request::GetFurniGoodListRequest);
            send_shop_list(state, uid, clock, "furni", None).await
        }
        Handler::ShopSocialGoodList => {
            let _ = parse!(dtnext_contract::request::GetSocialGoodListRequest);
            send_shop_list(state, uid, clock, "social", None).await
        }
        Handler::ShopVoucherSkinGoodList => {
            let _ = parse!(dtnext_contract::request::GetVoucherSkinGoodListRequest);
            send_shop_list(state, uid, clock, "voucher-skin", None).await
        }
        Handler::ShopGoodPurchaseState => {
            let request = parse!(dtnext_contract::request::GetGoodPurchaseStateRequest);
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopPurchaseState {
                uid: uid_for_shard,
                good_id_map: Some(request.good_id_map),
                reply,
            })
            .await
        }
        Handler::ShopCashPurchaseResult => {
            let _ = parse!(dtnext_contract::request::ShopCashGoodPurchaseRequest);
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopCashPurchaseResult {
                uid: uid_for_shard,
                reply,
            })
            .await
        }
        Handler::ShopCheckForbidden => {
            let _ = parse!(dtnext_contract::request::PlayerSyncParam);
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopCheckForbidden {
                uid: uid_for_shard,
                reply,
            })
            .await
        }
        Handler::ShopDecomposePotentialItem => {
            let request = parse!(dtnext_contract::request::DecomposePotentialItemRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: false,
                char_inst_ids: request.char_inst_id_list,
                reply,
            })
            .await
        }
        Handler::ShopDecomposeClassicPotentialItem => {
            let request = parse!(dtnext_contract::request::DecomposeClassicPotentialItemRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: true,
                char_inst_ids: request.char_inst_id_list,
                reply,
            })
            .await
        }
        Handler::ShopUseVoucherSkin => {
            let request = parse!(dtnext_contract::request::VoucherSkinUseRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopUseVoucherSkin {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                skin_id: request.skin_id,
                item_id: request.item_id,
                inst_id: request.inst_id,
                reply,
            })
            .await
        }
        _ => unreachable!("non-shop handler routed to shop routes"),
    };

    Ok(shard_reply(out, status))
}
