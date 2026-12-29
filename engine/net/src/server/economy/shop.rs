pub(in crate::server) mod template;

use dtnext_rules::{BuyOutcome, RewardBundle, ShopListKind, ShopPurchase};
use dtnext_shard::player_ops::shop::ShopList;
use dtnext_shard::player_ops;
use serde_json::to_vec;

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    shop;
    [player_ops::shop, classic = false] { decompose_potential_item as ShopDecomposePotential, }
    [player_ops::shop, classic = true] { decompose_classic_potential_item as ShopDecomposePotential, }
    [ShopList { kind = ShopListKind }] {
        low_good_list as Low, high_good_list as High, classic_good_list as Classic,
        extra_good_list as Extra, lmtgs_good_list as Lmtgs, epgs_good_list as Epgs,
        rep_good_list as Rep, cash_good_list as Cash, gp_good_list as Gp,
        furni_good_list as Furni, social_good_list as Social, skin_good_list as Skin,
        voucher_skin_good_list as VoucherSkin,
    }
    [player_ops::shop] {
        good_purchase_state as ShopPurchaseState,
        cash_purchase_result as ShopCashPurchaseResult,
        check_forbidden as ShopCheckForbidden,
        use_voucher_skin as ShopUseVoucherSkin,
    }
}

fn items_json(items: &[RewardBundle]) -> serde_json::Result<Vec<u8>> {
    to_vec(items)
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

macro_rules! bind_purchases {
    ($domain:ident($purchase:ident);
        $($action:ident $(=> $variant:ident)? $(($kind:ident))? $(, $op:ident)?;)+
    ) => {
        macro_rules! bind {
            $(($action, $cmd:ident, $request:ident, $input:tt, $encoder:ident, $output:tt, [() ()]) => {
                $crate::server::bindings::player_commands! {
                    $action(req: dtnext_contract::request::$request) =>
                        dtnext_shard::PlayerUpdate::$domain($(dtnext_shard::$op,)? |_out, delta| {
                            $crate::server::economy::shop::bind_purchases!(
                                dtnext_contract::response::$encoder, _out, delta, $output
                            )
                        }).bind($crate::server::bindings::mapped_command!(
                            req, $purchase $(::$variant)?, $input $(, kind: ShopListKind::$kind)?
                        ));
                }
            };)+
            ($other:ident, manual) => {};
            ($other:ident, $cmd:ident, $request:ident, $input:tt, $encoder:ident, $output:tt, $policy:tt) => {};
        }
        dtnext_contract::for_each_delta_handler!($domain, bind);
    };
    ($body:path, $out:ident, $delta:ident, {item_list: Json, delta: Delta}) => {
        Ok($body(&serde_json::to_vec(&$out.items)?, $delta))
    };
    ($body:path, $out:ident, $delta:ident, {result: I64, items: Json, delta: Delta}) => {
        with_result($out, $delta, $body)
    };
    ($body:path, $out:ident, $delta:ident, {items: Json, delta: Delta}) => {
        Ok($body(&items_json(&$out.items)?, $delta))
    };
    ($body:path, $out:ident, $delta:ident, {skin_id: Json, items: Json, delta: Delta}) => {
        Ok($body(&to_vec(&$out.skin_id)?, &items_json(&$out.items)?, $delta))
    };
    ($body:path, $out:ident, $delta:ident, {delta: Delta}) => {
        Ok($body($delta))
    };
}

pub(crate) use bind_purchases;

bind_purchases! {
    shop(ShopPurchase);
    buy_classic_good => Store(Classic), OP_SHOP_BUY_CLASSIC_GOOD;
    buy_epgs_good => Store(Epgs), OP_SHOP_BUY_EPGS_GOOD;
    buy_extra_good => Store(Extra), OP_SHOP_BUY_EXTRA_GOOD;
    buy_high_good => Store(High), OP_SHOP_BUY_HIGH_GOOD;
    buy_lmtgs_good => Store(Lmtgs), OP_SHOP_BUY_LMTGS_GOOD;
    buy_low_good => Store(Low), OP_SHOP_BUY_LOW_GOOD;
    buy_rep_good => Store(Rep), OP_SHOP_BUY_REP_GOOD;
    buy_social_good => Store(Social), OP_SHOP_BUY_SOCIAL_GOOD;
    buy_furni_good => FurniGood, OP_SHOP_BUY_FURNI_GOOD;
    buy_furni_group => FurniGroup, OP_SHOP_BUY_FURNI_GROUP;
    buy_skin_good => Skin, OP_SHOP_BUY_SKIN_GOOD;
    buy_gacha_skin_good => GachaSkin, OP_SHOP_BUY_GACHA_SKIN_GOOD;
    buy_cash_good => Cash, OP_SHOP_BUY_CASH_GOOD;
    buy_gp_good => Gp, OP_SHOP_BUY_GP_GOOD;
    buy_gp_good_with_ticket => GpWithTicket, OP_SHOP_BUY_GP_GOOD_WITH_TICKET;
}
