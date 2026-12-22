pub(crate) mod shop {
    mod lists {
        use dtnext_contract::request;
        use dtnext_rules::ShopListKind;
        use dtnext_shard::player_ops;

        use crate::bindings::PlayerResponse;
        use crate::server::PostContext;

        macro_rules! good_lists {
    ($($action:ident($request:ident) => $kind:ident),+ $(,)?) => {
        crate::bindings::player_commands! {
            $($action(_: request::$request) => player_ops::shop::ShopList {
                kind: ShopListKind::$kind,
            };)+
        }
    };
}

        good_lists! {
            low_good_list(GetLowGoodListRequest) => Low,
            high_good_list(GetHighGoodListRequest) => High,
            classic_good_list(GetClassicGoodListRequest) => Classic,
            extra_good_list(GetExtraGoodListRequest) => Extra,
            lmtgs_good_list(GetLMTGSGoodListRequest) => Lmtgs,
            epgs_good_list(GetEPGSGoodListRequest) => Epgs,
            rep_good_list(GetREPGoodListRequest) => Rep,
            cash_good_list(GetCashGoodListRequest) => Cash,
            gp_good_list(GetGPGoodListRequest) => Gp,
            furni_good_list(GetFurniGoodListRequest) => Furni,
            social_good_list(GetSocialGoodListRequest) => Social,
            skin_good_list(GetSkinGoodListRequest) => Skin,
            voucher_skin_good_list(GetVoucherSkinGoodListRequest) => VoucherSkin,
        }

        crate::bindings::player_commands! {
            good_purchase_state(request::GetGoodPurchaseStateRequest => player_ops::shop::ShopPurchaseState { good_id_map });
            cash_purchase_result(_: request::ShopCashGoodPurchaseRequest) =>
                player_ops::shop::ShopCashPurchaseResult {};
            check_forbidden(_: request::PlayerSyncParam) =>
                player_ops::shop::ShopCheckForbidden {};
            decompose_potential_item(request: request::DecomposePotentialItemRequest) =>
                player_ops::shop::ShopDecomposePotential {
                    classic: false,
                    char_inst_ids: request.char_inst_id_list,
                };
            decompose_classic_potential_item(request: request::DecomposeClassicPotentialItemRequest) =>
                player_ops::shop::ShopDecomposePotential {
                    classic: true,
                    char_inst_ids: request.char_inst_id_list,
                };
            use_voucher_skin(request::VoucherSkinUseRequest =>
                player_ops::shop::ShopUseVoucherSkin { good_id, skin_id, item_id, inst_id });
        }
    }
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
        crate::bindings::player_commands! {
            $binding(req: request::$request) => PlayerUpdate::shop(shard::$op, |outcome, delta| {
                with_result(outcome, delta, response::$body)
            }).bind(ShopPurchase::Store {
                kind: ShopListKind::$kind,
                good_id: req.good_id,
                count: req.count,
            });
        }
    };
}

    store_good!(
        buy_classic_good,
        BuyClassicGoodRequest,
        Classic,
        OP_SHOP_BUY_CLASSIC_GOOD,
        shop_buy_classic_good_body
    );
    store_good!(
        buy_epgs_good,
        BuyEPGSGoodRequest,
        Epgs,
        OP_SHOP_BUY_EPGS_GOOD,
        shop_buy_epgs_good_body
    );
    store_good!(
        buy_extra_good,
        BuyExtraGoodRequest,
        Extra,
        OP_SHOP_BUY_EXTRA_GOOD,
        shop_buy_extra_good_body
    );
    store_good!(
        buy_high_good,
        BuyHighGoodRequest,
        High,
        OP_SHOP_BUY_HIGH_GOOD,
        shop_buy_high_good_body
    );
    store_good!(
        buy_lmtgs_good,
        BuyLMTGSGoodRequest,
        Lmtgs,
        OP_SHOP_BUY_LMTGS_GOOD,
        shop_buy_lmtgs_good_body
    );
    store_good!(
        buy_low_good,
        BuyLowGoodRequest,
        Low,
        OP_SHOP_BUY_LOW_GOOD,
        shop_buy_low_good_body
    );
    store_good!(
        buy_rep_good,
        BuyREPGoodRequest,
        Rep,
        OP_SHOP_BUY_REP_GOOD,
        shop_buy_rep_good_body
    );
    store_good!(
        buy_social_good,
        BuySocialGoodRequest,
        Social,
        OP_SHOP_BUY_SOCIAL_GOOD,
        shop_buy_social_good_body
    );

    crate::bindings::player_commands! {
        buy_furni_good(request: request::BuildingBuyFurnitureGoodRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_FURNI_GOOD, |outcome, delta| {
                with_result(outcome, delta, response::shop_buy_furni_good_body)
            }).bind(ShopPurchase::FurniGood {
                good_id: request.good_id,
                buy_count: request.buy_count,
                cost_type: request.cost_type,
            });
        buy_furni_group(request: request::BuyFurnGroupRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_FURNI_GROUP, |outcome, delta| {
                with_result(outcome, delta, response::shop_buy_furni_group_body)
            }).bind(ShopPurchase::FurniGroup {
                group_id: request.group_id,
                goods: request.goods,
                cost_type: request.cost_type,
            });
        buy_skin_good(request: request::BuySkinGoodRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_SKIN_GOOD, |_, delta| {
                Ok(response::shop_buy_skin_good_body(delta))
            }).bind(ShopPurchase::Skin { good_id: request.good_id });
        buy_gacha_skin_good(request: request::BuyBlindboxRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_GACHA_SKIN_GOOD, |outcome, delta| {
                Ok(response::shop_buy_gacha_skin_good_body(
                    &to_vec(&outcome.skin_id)?,
                    &items_json(&outcome.items)?,
                    delta,
                ))
            }).bind(ShopPurchase::GachaSkin { good_id: request.good_id });
        buy_cash_good(request: request::BuyCashGoodRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_CASH_GOOD, |outcome, delta| {
                Ok(response::shop_buy_cash_good_body(&items_json(&outcome.items)?, delta))
            }).bind(ShopPurchase::Cash { good_id: request.good_id });
        buy_gp_good(request: request::BuyGPGoodRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_GP_GOOD, |outcome, delta| {
                Ok(response::shop_buy_gp_good_body(&items_json(&outcome.items)?, delta))
            }).bind(ShopPurchase::Gp { good_id: request.good_id });
        buy_gp_good_with_ticket(request: request::BuyGpGoodWithTicketRequest) =>
            PlayerUpdate::shop(shard::OP_SHOP_BUY_GP_GOOD_WITH_TICKET, |outcome, delta| {
                with_result(outcome, delta, response::shop_buy_gp_good_with_ticket_body)
            }).bind(ShopPurchase::GpWithTicket {
                good_id: request.good_id,
                ticket_id: request.ticket_id,
            });
    }
}

pub(crate) mod template_shop {
    use dtnext_contract::{request, response};
    use dtnext_rules::TemplateShopPurchase;
    use dtnext_shard::player_ops;
    use dtnext_shard::PlayerUpdate;

    use super::PlayerResponse;
    use crate::server::PostContext;

    crate::bindings::player_commands! {
        buy_good(request: request::TemplateBuyGoodRequest) => PlayerUpdate::template_shop(|outcome, delta| {
            Ok(response::template_shop_buy_good_body(&serde_json::to_vec(&outcome.items)?, delta))
        }).bind(TemplateShopPurchase {
            shop_id: request.shop_id,
            good_id: request.good_id,
            count: request.count,
        });
        get_good_list(req: request::TemplateGetGoodListRequest) =>
            player_ops::shop::TemplateShopGetGoodList { shop_id: req.shop_id };
    }
}
