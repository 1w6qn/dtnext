use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::Handler;
use dtnext_core::Clock;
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

async fn send_shop_purchase(
    state: &ServerState,
    uid: &str,
    clock: Clock,
    kind: &str,
    good_id: String,
    count: i64,
) -> Option<dtnext_shard::ShardResult> {
    let now = clock.server_time_seconds();
    let uid_for_shard = uid.to_owned();
    send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGood {
        uid: uid_for_shard,
        now,
        kind: kind.to_owned(),
        good_id,
        count,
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
            let _ = parse!(dtnext_contract::request::GetCashGoodPurchaseResultRequest);
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopCashPurchaseResult {
                uid: uid_for_shard,
                reply,
            })
            .await
        }
        Handler::ShopCheckForbidden => {
            let _ = parse!(dtnext_contract::request::PlayerCheckForbiddenRequest);
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopCheckForbidden {
                uid: uid_for_shard,
                reply,
            })
            .await
        }
        Handler::ShopBuyLowGood => {
            let request = parse!(dtnext_contract::request::BuyLowGoodRequest);
            send_shop_purchase(state, uid, clock, "low", request.good_id, request.count).await
        }
        Handler::ShopBuyHighGood => {
            let request = parse!(dtnext_contract::request::BuyHighGoodRequest);
            send_shop_purchase(state, uid, clock, "high", request.good_id, request.count).await
        }
        Handler::ShopBuyClassicGood => {
            let request = parse!(dtnext_contract::request::BuyClassicGoodRequest);
            send_shop_purchase(state, uid, clock, "classic", request.good_id, request.count).await
        }
        Handler::ShopBuyExtraGood => {
            let request = parse!(dtnext_contract::request::BuyExtraGoodRequest);
            send_shop_purchase(state, uid, clock, "extra", request.good_id, request.count).await
        }
        Handler::ShopBuyLmtgsGood => {
            let request = parse!(dtnext_contract::request::BuyLMTGSGoodRequest);
            send_shop_purchase(state, uid, clock, "lmtgs", request.good_id, request.count).await
        }
        Handler::ShopBuyEpgsGood => {
            let request = parse!(dtnext_contract::request::BuyEPGSGoodRequest);
            send_shop_purchase(state, uid, clock, "epgs", request.good_id, request.count).await
        }
        Handler::ShopBuyRepGood => {
            let request = parse!(dtnext_contract::request::BuyREPGoodRequest);
            send_shop_purchase(state, uid, clock, "rep", request.good_id, request.count).await
        }
        Handler::ShopBuySocialGood => {
            let request = parse!(dtnext_contract::request::BuySocialGoodRequest);
            send_shop_purchase(state, uid, clock, "social", request.good_id, request.count).await
        }
        Handler::ShopBuyCashGood => {
            let request = parse!(dtnext_contract::request::BuyCashGoodRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyCashGood {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                reply,
            })
            .await
        }
        Handler::ShopBuyFurniGood => {
            let request = parse!(dtnext_contract::request::BuildingBuyFurnitureGoodRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyFurniGood {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                buy_count: request.buy_count,
                cost_type: request.cost_type,
                reply,
            })
            .await
        }
        Handler::ShopBuyFurniGroup => {
            let request = parse!(dtnext_contract::request::BuyFurnGroupRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyFurniGroup {
                uid: uid_for_shard,
                now,
                group_id: request.group_id,
                goods: request.goods,
                cost_type: request.cost_type,
                reply,
            })
            .await
        }
        Handler::ShopBuySkinGood => {
            let request = parse!(dtnext_contract::request::BuySkinGoodRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuySkinGood {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                reply,
            })
            .await
        }
        Handler::ShopBuyGachaSkinGood => {
            let request = parse!(dtnext_contract::request::BuyBlindboxRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGachaSkinGood {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                reply,
            })
            .await
        }
        Handler::ShopBuyGpGood => {
            let request = parse!(dtnext_contract::request::BuyGPGoodRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGpGood {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                reply,
            })
            .await
        }
        Handler::ShopBuyGpGoodWithTicket => {
            let request = parse!(dtnext_contract::request::BuyGpGoodWithTicketRequest);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.to_owned();
            send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGpGoodWithTicket {
                uid: uid_for_shard,
                now,
                good_id: request.good_id,
                ticket_id: request.ticket_id,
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
