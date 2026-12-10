use dtnext_contract::request;
use dtnext_shard::player_ops;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

async fn shop_list(
    ctx: PostContext<'_>,
    kind: &str,
    char_id_list: Option<Vec<String>>,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopList {
            kind: kind.to_owned(),
            char_id_list,
        })
        .await
}

macro_rules! good_lists {
    ($($action:ident($request:ident) => $kind:literal),+ $(,)?) => {
        $(pub(crate) async fn $action(ctx: PostContext<'_>, _: request::$request) -> PlayerResponse {
            shop_list(ctx, $kind, None).await
        })+
    };
}

good_lists! {
    low_good_list(GetLowGoodListRequest) => "low",
    high_good_list(GetHighGoodListRequest) => "high",
    classic_good_list(GetClassicGoodListRequest) => "classic",
    extra_good_list(GetExtraGoodListRequest) => "extra",
    lmtgs_good_list(GetLMTGSGoodListRequest) => "lmtgs",
    epgs_good_list(GetEPGSGoodListRequest) => "epgs",
    rep_good_list(GetREPGoodListRequest) => "rep",
    cash_good_list(GetCashGoodListRequest) => "cash",
    gp_good_list(GetGPGoodListRequest) => "gp",
    furni_good_list(GetFurniGoodListRequest) => "furni",
    social_good_list(GetSocialGoodListRequest) => "social",
    voucher_skin_good_list(GetVoucherSkinGoodListRequest) => "voucher-skin",
}

pub(crate) async fn skin_good_list(
    ctx: PostContext<'_>,
    request: request::GetSkinGoodListRequest,
) -> PlayerResponse {
    shop_list(ctx, "skin", request.char_id_list).await
}

pub(crate) async fn good_purchase_state(
    ctx: PostContext<'_>,
    request: request::GetGoodPurchaseStateRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopPurchaseState {
            good_id_map: Some(request.good_id_map),
        })
        .await
}

pub(crate) async fn cash_purchase_result(
    ctx: PostContext<'_>,
    _req: request::ShopCashGoodPurchaseRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopCashPurchaseResult {})
        .await
}

pub(crate) async fn check_forbidden(
    ctx: PostContext<'_>,
    _req: request::PlayerSyncParam,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopCheckForbidden {})
        .await
}

pub(crate) async fn decompose_potential_item(
    ctx: PostContext<'_>,
    request: request::DecomposePotentialItemRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopDecomposePotential {
            classic: false,
            char_inst_ids: request.char_inst_id_list,
        })
        .await
}

pub(crate) async fn decompose_classic_potential_item(
    ctx: PostContext<'_>,
    request: request::DecomposeClassicPotentialItemRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopDecomposePotential {
            classic: true,
            char_inst_ids: request.char_inst_id_list,
        })
        .await
}

pub(crate) async fn use_voucher_skin(
    ctx: PostContext<'_>,
    request: request::VoucherSkinUseRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::shop::ShopUseVoucherSkin {
            good_id: request.good_id,
            skin_id: request.skin_id,
            item_id: request.item_id,
            inst_id: request.inst_id,
        })
        .await
}
