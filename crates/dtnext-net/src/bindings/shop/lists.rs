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
    good_purchase_state(request: request::GetGoodPurchaseStateRequest) =>
        player_ops::shop::ShopPurchaseState { good_id_map: request.good_id_map };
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
    use_voucher_skin(request: request::VoucherSkinUseRequest) =>
        player_ops::shop::ShopUseVoucherSkin {
            good_id: request.good_id,
            skin_id: request.skin_id,
            item_id: request.item_id,
            inst_id: request.inst_id,
        };
}
