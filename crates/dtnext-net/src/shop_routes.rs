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

enum ShopCommand {
    List {
        kind: &'static str,
        char_id_list: Option<Vec<String>>,
    },
    Purchase {
        kind: &'static str,
        good_id: String,
        count: i64,
    },
    Special(ShopSpecialCommand),
}

enum ShopSpecialCommand {
    PurchaseState {
        good_id_map: serde_json::Value,
    },
    CashPurchaseResult,
    CheckForbidden,
    BuyCash {
        good_id: String,
    },
    BuyFurni {
        good_id: String,
        buy_count: i64,
        cost_type: Option<String>,
    },
    BuyFurniGroup {
        group_id: Option<String>,
        goods: serde_json::Value,
        cost_type: Option<String>,
    },
    BuySkin {
        good_id: String,
    },
    BuyGachaSkin {
        good_id: String,
    },
    BuyGp {
        good_id: String,
    },
    BuyGpWithTicket {
        good_id: String,
        ticket_id: String,
    },
    DecomposePotential {
        classic: bool,
        char_inst_ids: Vec<String>,
    },
    UseVoucherSkin {
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
    },
}

async fn send_shop_command(
    state: &ServerState,
    uid: &str,
    command: ShopCommand,
    clock: Clock,
) -> Option<dtnext_shard::ShardResult> {
    match command {
        ShopCommand::List { kind, char_id_list } => {
            let uid_for_shard = uid.to_owned();
            let now = clock.server_time_seconds();
            send_to_shard(state, uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: kind.to_owned(),
                char_id_list,
                reply,
            })
            .await
        }
        ShopCommand::Purchase {
            kind,
            good_id,
            count,
        } => {
            let uid_for_shard = uid.to_owned();
            let now = clock.server_time_seconds();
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
        ShopCommand::Special(special) => match special {
            ShopSpecialCommand::PurchaseState { good_id_map } => {
                let uid_for_shard = uid.to_owned();
                send_to_shard(state, uid, |reply| ShardRequest::ShopPurchaseState {
                    uid: uid_for_shard,
                    good_id_map: Some(good_id_map),
                    reply,
                })
                .await
            }
            ShopSpecialCommand::CashPurchaseResult => {
                let uid_for_shard = uid.to_owned();
                send_to_shard(state, uid, |reply| ShardRequest::ShopCashPurchaseResult {
                    uid: uid_for_shard,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::CheckForbidden => {
                let uid_for_shard = uid.to_owned();
                send_to_shard(state, uid, |reply| ShardRequest::ShopCheckForbidden {
                    uid: uid_for_shard,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyCash { good_id } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyCashGood {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyFurni {
                good_id,
                buy_count,
                cost_type,
            } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyFurniGood {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    buy_count,
                    cost_type,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyFurniGroup {
                group_id,
                goods,
                cost_type,
            } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyFurniGroup {
                    uid: uid_for_shard,
                    now,
                    group_id,
                    goods,
                    cost_type,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuySkin { good_id } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuySkinGood {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyGachaSkin { good_id } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGachaSkinGood {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyGp { good_id } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGpGood {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::BuyGpWithTicket { good_id, ticket_id } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopBuyGpGoodWithTicket {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    ticket_id,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::DecomposePotential {
                classic,
                char_inst_ids,
            } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopDecomposePotential {
                    uid: uid_for_shard,
                    now,
                    classic,
                    char_inst_ids,
                    reply,
                })
                .await
            }
            ShopSpecialCommand::UseVoucherSkin {
                good_id,
                skin_id,
                item_id,
                inst_id,
            } => {
                let uid_for_shard = uid.to_owned();
                let now = clock.server_time_seconds();
                send_to_shard(state, uid, |reply| ShardRequest::ShopUseVoucherSkin {
                    uid: uid_for_shard,
                    now,
                    good_id,
                    skin_id,
                    item_id,
                    inst_id,
                    reply,
                })
                .await
            }
        },
    }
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

    let command = match handler {
        Handler::ShopLowGoodList => {
            let _ = parse!(dtnext_contract::request::GetLowGoodListRequest);
            ShopCommand::List {
                kind: "low",
                char_id_list: None,
            }
        }
        Handler::ShopHighGoodList => {
            let _ = parse!(dtnext_contract::request::GetHighGoodListRequest);
            ShopCommand::List {
                kind: "high",
                char_id_list: None,
            }
        }
        Handler::ShopClassicGoodList => {
            let _ = parse!(dtnext_contract::request::GetClassicGoodListRequest);
            ShopCommand::List {
                kind: "classic",
                char_id_list: None,
            }
        }
        Handler::ShopExtraGoodList => {
            let _ = parse!(dtnext_contract::request::GetExtraGoodListRequest);
            ShopCommand::List {
                kind: "extra",
                char_id_list: None,
            }
        }
        Handler::ShopLmtgsGoodList => {
            let _ = parse!(dtnext_contract::request::GetLMTGSGoodListRequest);
            ShopCommand::List {
                kind: "lmtgs",
                char_id_list: None,
            }
        }
        Handler::ShopEpgsGoodList => {
            let _ = parse!(dtnext_contract::request::GetEPGSGoodListRequest);
            ShopCommand::List {
                kind: "epgs",
                char_id_list: None,
            }
        }
        Handler::ShopRepGoodList => {
            let _ = parse!(dtnext_contract::request::GetREPGoodListRequest);
            ShopCommand::List {
                kind: "rep",
                char_id_list: None,
            }
        }
        Handler::ShopSkinGoodList => {
            let request = parse!(dtnext_contract::request::GetSkinGoodListRequest);
            ShopCommand::List {
                kind: "skin",
                char_id_list: request.char_id_list,
            }
        }
        Handler::ShopCashGoodList => {
            let _ = parse!(dtnext_contract::request::GetCashGoodListRequest);
            ShopCommand::List {
                kind: "cash",
                char_id_list: None,
            }
        }
        Handler::ShopGpGoodList => {
            let _ = parse!(dtnext_contract::request::GetGPGoodListRequest);
            ShopCommand::List {
                kind: "gp",
                char_id_list: None,
            }
        }
        Handler::ShopFurniGoodList => {
            let _ = parse!(dtnext_contract::request::GetFurniGoodListRequest);
            ShopCommand::List {
                kind: "furni",
                char_id_list: None,
            }
        }
        Handler::ShopSocialGoodList => {
            let _ = parse!(dtnext_contract::request::GetSocialGoodListRequest);
            ShopCommand::List {
                kind: "social",
                char_id_list: None,
            }
        }
        Handler::ShopVoucherSkinGoodList => {
            let _ = parse!(dtnext_contract::request::GetVoucherSkinGoodListRequest);
            ShopCommand::List {
                kind: "voucher-skin",
                char_id_list: None,
            }
        }
        Handler::ShopGoodPurchaseState => {
            let request = parse!(dtnext_contract::request::GetGoodPurchaseStateRequest);
            ShopCommand::Special(ShopSpecialCommand::PurchaseState {
                good_id_map: request.good_id_map,
            })
        }
        Handler::ShopCashPurchaseResult => {
            let _ = parse!(dtnext_contract::request::GetCashGoodPurchaseResultRequest);
            ShopCommand::Special(ShopSpecialCommand::CashPurchaseResult)
        }
        Handler::ShopCheckForbidden => {
            let _ = parse!(dtnext_contract::request::PlayerCheckForbiddenRequest);
            ShopCommand::Special(ShopSpecialCommand::CheckForbidden)
        }
        Handler::ShopBuyLowGood => {
            let request = parse!(dtnext_contract::request::BuyLowGoodRequest);
            ShopCommand::Purchase {
                kind: "low",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyHighGood => {
            let request = parse!(dtnext_contract::request::BuyHighGoodRequest);
            ShopCommand::Purchase {
                kind: "high",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyClassicGood => {
            let request = parse!(dtnext_contract::request::BuyClassicGoodRequest);
            ShopCommand::Purchase {
                kind: "classic",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyExtraGood => {
            let request = parse!(dtnext_contract::request::BuyExtraGoodRequest);
            ShopCommand::Purchase {
                kind: "extra",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyLmtgsGood => {
            let request = parse!(dtnext_contract::request::BuyLMTGSGoodRequest);
            ShopCommand::Purchase {
                kind: "lmtgs",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyEpgsGood => {
            let request = parse!(dtnext_contract::request::BuyEPGSGoodRequest);
            ShopCommand::Purchase {
                kind: "epgs",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyRepGood => {
            let request = parse!(dtnext_contract::request::BuyREPGoodRequest);
            ShopCommand::Purchase {
                kind: "rep",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuySocialGood => {
            let request = parse!(dtnext_contract::request::BuySocialGoodRequest);
            ShopCommand::Purchase {
                kind: "social",
                good_id: request.good_id,
                count: request.count,
            }
        }
        Handler::ShopBuyCashGood => {
            let request = parse!(dtnext_contract::request::BuyCashGoodRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyCash {
                good_id: request.good_id,
            })
        }
        Handler::ShopBuyFurniGood => {
            let request = parse!(dtnext_contract::request::BuildingBuyFurnitureGoodRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyFurni {
                good_id: request.good_id,
                buy_count: request.buy_count,
                cost_type: request.cost_type,
            })
        }
        Handler::ShopBuyFurniGroup => {
            let request = parse!(dtnext_contract::request::BuyFurnGroupRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyFurniGroup {
                group_id: request.group_id,
                goods: request.goods,
                cost_type: request.cost_type,
            })
        }
        Handler::ShopBuySkinGood => {
            let request = parse!(dtnext_contract::request::BuySkinGoodRequest);
            ShopCommand::Special(ShopSpecialCommand::BuySkin {
                good_id: request.good_id,
            })
        }
        Handler::ShopBuyGachaSkinGood => {
            let request = parse!(dtnext_contract::request::BuyBlindboxRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyGachaSkin {
                good_id: request.good_id,
            })
        }
        Handler::ShopBuyGpGood => {
            let request = parse!(dtnext_contract::request::BuyGPGoodRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyGp {
                good_id: request.good_id,
            })
        }
        Handler::ShopBuyGpGoodWithTicket => {
            let request = parse!(dtnext_contract::request::BuyGpGoodWithTicketRequest);
            ShopCommand::Special(ShopSpecialCommand::BuyGpWithTicket {
                good_id: request.good_id,
                ticket_id: request.ticket_id,
            })
        }
        Handler::ShopDecomposePotentialItem => {
            let request = parse!(dtnext_contract::request::DecomposePotentialItemRequest);
            ShopCommand::Special(ShopSpecialCommand::DecomposePotential {
                classic: false,
                char_inst_ids: request.char_inst_id_list,
            })
        }
        Handler::ShopDecomposeClassicPotentialItem => {
            let request = parse!(dtnext_contract::request::DecomposeClassicPotentialItemRequest);
            ShopCommand::Special(ShopSpecialCommand::DecomposePotential {
                classic: true,
                char_inst_ids: request.char_inst_id_list,
            })
        }
        Handler::ShopUseVoucherSkin => {
            let request = parse!(dtnext_contract::request::VoucherSkinUseRequest);
            ShopCommand::Special(ShopSpecialCommand::UseVoucherSkin {
                good_id: request.good_id,
                skin_id: request.skin_id,
                item_id: request.item_id,
                inst_id: request.inst_id,
            })
        }
        _ => unreachable!("non-shop handler routed to shop routes"),
    };

    let out = send_shop_command(state, uid, command, clock).await;
    Ok(shard_reply(out, status))
}
