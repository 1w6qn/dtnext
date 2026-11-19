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

    match handler {
        Handler::ShopLowGoodList => {
            let Some(_req) = dtnext_contract::request::GetLowGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "low".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopHighGoodList => {
            let Some(_req) = dtnext_contract::request::GetHighGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "high".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopClassicGoodList => {
            let Some(_req) = dtnext_contract::request::GetClassicGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "classic".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopExtraGoodList => {
            let Some(_req) = dtnext_contract::request::GetExtraGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "extra".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopLmtgsGoodList => {
            let Some(_req) = dtnext_contract::request::GetLMTGSGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "lmtgs".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopEpgsGoodList => {
            let Some(_req) = dtnext_contract::request::GetEPGSGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "epgs".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopRepGoodList => {
            let Some(_req) = dtnext_contract::request::GetREPGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "rep".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopSkinGoodList => {
            let Some(req) = dtnext_contract::request::GetSkinGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "skin".to_string(),
                char_id_list: req.char_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopCashGoodList => {
            let Some(_req) = dtnext_contract::request::GetCashGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "cash".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopGpGoodList => {
            let Some(_req) = dtnext_contract::request::GetGPGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "gp".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopFurniGoodList => {
            let Some(_req) = dtnext_contract::request::GetFurniGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "furni".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopSocialGoodList => {
            let Some(_req) = dtnext_contract::request::GetSocialGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "social".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopVoucherSkinGoodList => {
            let Some(_req) =
                dtnext_contract::request::GetVoucherSkinGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "voucher-skin".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopGoodPurchaseState => {
            let Some(req) =
                dtnext_contract::request::GetGoodPurchaseStateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopPurchaseState {
                uid: uid_for_shard,
                good_id_map: Some(req.good_id_map),
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopCashPurchaseResult => {
            let Some(_req) =
                dtnext_contract::request::GetCashGoodPurchaseResultRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopCashPurchaseResult {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopCheckForbidden => {
            let Some(_req) =
                dtnext_contract::request::PlayerCheckForbiddenRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopCheckForbidden {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyLowGood => {
            let Some(req) = dtnext_contract::request::BuyLowGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "low".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyHighGood => {
            let Some(req) = dtnext_contract::request::BuyHighGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "high".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyClassicGood => {
            let Some(req) = dtnext_contract::request::BuyClassicGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "classic".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyExtraGood => {
            let Some(req) = dtnext_contract::request::BuyExtraGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "extra".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyLmtgsGood => {
            let Some(req) = dtnext_contract::request::BuyLMTGSGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "lmtgs".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyEpgsGood => {
            let Some(req) = dtnext_contract::request::BuyEPGSGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "epgs".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyRepGood => {
            let Some(req) = dtnext_contract::request::BuyREPGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "rep".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuySocialGood => {
            let Some(req) = dtnext_contract::request::BuySocialGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "social".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyCashGood => {
            let Some(req) = dtnext_contract::request::BuyCashGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyCashGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyFurniGood => {
            let Some(req) =
                dtnext_contract::request::BuildingBuyFurnitureGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyFurniGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                buy_count: req.buy_count,
                cost_type: req.cost_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyFurniGroup => {
            let Some(req) = dtnext_contract::request::BuyFurnGroupRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyFurniGroup {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                goods: req.goods,
                cost_type: req.cost_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuySkinGood => {
            let Some(_req) = dtnext_contract::request::BuySkinGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuySkinGood {
                uid: uid_for_shard,
                now,
                good_id: _req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyGachaSkinGood => {
            let Some(req) = dtnext_contract::request::BuyBlindboxRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGachaSkinGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyGpGood => {
            let Some(req) = dtnext_contract::request::BuyGPGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGpGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopBuyGpGoodWithTicket => {
            let Some(req) = dtnext_contract::request::BuyGpGoodWithTicketRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ShopBuyGpGoodWithTicket {
                    uid: uid_for_shard,
                    now,
                    good_id: req.good_id,
                    ticket_id: req.ticket_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopDecomposePotentialItem => {
            let Some(req) =
                dtnext_contract::request::DecomposePotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: false,
                char_inst_ids: req.char_inst_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopDecomposeClassicPotentialItem => {
            let Some(req) =
                dtnext_contract::request::DecomposeClassicPotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: true,
                char_inst_ids: req.char_inst_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        Handler::ShopUseVoucherSkin => {
            let Some(req) = dtnext_contract::request::VoucherSkinUseRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopUseVoucherSkin {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                skin_id: req.skin_id,
                item_id: req.item_id,
                inst_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, status))
        }
        _ => unreachable!("non-shop handler routed to shop routes"),
    }
}
