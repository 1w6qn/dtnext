mod lists;
pub(crate) use lists::*;

use dtnext_contract::{request, response};
use dtnext_rules::{BuyOutcome, GrantedItem, ShopListKind, ShopPurchase};
use dtnext_shard::{self as shard, PlayerUpdate};
use serde_json::to_vec;

use super::PlayerResponse;
use crate::server::PostContext;

fn items_json(items: &[GrantedItem]) -> serde_json::Result<Vec<u8>> {
    to_vec(&items.iter().map(GrantedItem::to_json).collect::<Vec<_>>())
}

fn with_result(
    outcome: BuyOutcome,
    delta: &[u8],
    body: fn(i64, &[u8], &[u8]) -> Vec<u8>,
) -> serde_json::Result<Vec<u8>> {
    let items = if !outcome.reward_items.is_empty() {
        to_vec(&outcome.reward_items)?
    } else if let Some(got) = outcome.selected_char {
        to_vec(&[serde_json::json!({
            "id": got.char_id, "count": 1, "type": "CHAR",
            "charGet": {
                "charId": got.char_id,
                "charInstId": got.char_inst_id,
                "isNew": got.is_new,
                "itemGet": got.items,
                "potent": null,
            },
        })])?
    } else {
        items_json(&outcome.items)?
    };
    Ok(body(0, &items, delta))
}

macro_rules! store_good {
    ($binding:ident, $request:ident, $kind:ident, $op:ident, $body:ident) => {
        pub(crate) async fn $binding(
            ctx: PostContext<'_>,
            request: request::$request,
        ) -> PlayerResponse {
            let command = ShopPurchase::Store {
                kind: ShopListKind::$kind,
                good_id: request.good_id,
                count: request.count,
            };
            let update = PlayerUpdate::shop(shard::$op, |outcome, delta| {
                with_result(outcome, delta, response::$body)
            });
            ctx.player().update(update, command).await
        }
    };
}

store_good!(buy_classic_good, BuyClassicGoodRequest, Classic, OP_SHOP_BUY_CLASSIC_GOOD, shop_buy_classic_good_body);
store_good!(buy_epgs_good, BuyEPGSGoodRequest, Epgs, OP_SHOP_BUY_EPGS_GOOD, shop_buy_epgs_good_body);
store_good!(buy_extra_good, BuyExtraGoodRequest, Extra, OP_SHOP_BUY_EXTRA_GOOD, shop_buy_extra_good_body);
store_good!(buy_high_good, BuyHighGoodRequest, High, OP_SHOP_BUY_HIGH_GOOD, shop_buy_high_good_body);
store_good!(buy_lmtgs_good, BuyLMTGSGoodRequest, Lmtgs, OP_SHOP_BUY_LMTGS_GOOD, shop_buy_lmtgs_good_body);
store_good!(buy_low_good, BuyLowGoodRequest, Low, OP_SHOP_BUY_LOW_GOOD, shop_buy_low_good_body);
store_good!(buy_rep_good, BuyREPGoodRequest, Rep, OP_SHOP_BUY_REP_GOOD, shop_buy_rep_good_body);
store_good!(buy_social_good, BuySocialGoodRequest, Social, OP_SHOP_BUY_SOCIAL_GOOD, shop_buy_social_good_body);

pub(crate) async fn buy_furni_good(
    ctx: PostContext<'_>,
    request: request::BuildingBuyFurnitureGoodRequest,
) -> PlayerResponse {
    let command = ShopPurchase::FurniGood {
        good_id: request.good_id,
        buy_count: request.buy_count,
        cost_type: request.cost_type,
    };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_FURNI_GOOD, |outcome, delta| {
        with_result(outcome, delta, response::shop_buy_furni_good_body)
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_furni_group(
    ctx: PostContext<'_>,
    request: request::BuyFurnGroupRequest,
) -> PlayerResponse {
    let command = ShopPurchase::FurniGroup {
        group_id: request.group_id,
        goods: request.goods,
        cost_type: request.cost_type,
    };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_FURNI_GROUP, |outcome, delta| {
        with_result(outcome, delta, response::shop_buy_furni_group_body)
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_skin_good(
    ctx: PostContext<'_>,
    request: request::BuySkinGoodRequest,
) -> PlayerResponse {
    let command = ShopPurchase::Skin { good_id: request.good_id };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_SKIN_GOOD, |_, delta| {
        Ok(response::shop_buy_skin_good_body(delta))
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_gacha_skin_good(
    ctx: PostContext<'_>,
    request: request::BuyBlindboxRequest,
) -> PlayerResponse {
    let command = ShopPurchase::GachaSkin { good_id: request.good_id };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_GACHA_SKIN_GOOD, |outcome, delta| {
        Ok(response::shop_buy_gacha_skin_good_body(
            &to_vec(&outcome.skin_id)?,
            &items_json(&outcome.items)?,
            delta,
        ))
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_cash_good(
    ctx: PostContext<'_>,
    request: request::BuyCashGoodRequest,
) -> PlayerResponse {
    let command = ShopPurchase::Cash { good_id: request.good_id };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_CASH_GOOD, |outcome, delta| {
        Ok(response::shop_buy_cash_good_body(&items_json(&outcome.items)?, delta))
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_gp_good(
    ctx: PostContext<'_>,
    request: request::BuyGPGoodRequest,
) -> PlayerResponse {
    let command = ShopPurchase::Gp { good_id: request.good_id };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_GP_GOOD, |outcome, delta| {
        Ok(response::shop_buy_gp_good_body(&items_json(&outcome.items)?, delta))
    });
    ctx.player().update(update, command).await
}

pub(crate) async fn buy_gp_good_with_ticket(
    ctx: PostContext<'_>,
    request: request::BuyGpGoodWithTicketRequest,
) -> PlayerResponse {
    let command = ShopPurchase::GpWithTicket {
        good_id: request.good_id,
        ticket_id: request.ticket_id,
    };
    let update = PlayerUpdate::shop(shard::OP_SHOP_BUY_GP_GOOD_WITH_TICKET, |outcome, delta| {
        with_result(outcome, delta, response::shop_buy_gp_good_with_ticket_body)
    });
    ctx.player().update(update, command).await
}
