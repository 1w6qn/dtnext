use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use dtnext_rules::ReslockKind;

pub(crate) async fn reslock_lock_inventory(
    ctx: PostContext<'_>,
    req: request::ReslockLockInventoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::Reslock {
            kind: ReslockKind::LockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        })
        .await
}

pub(crate) async fn reslock_unlock_inventory(
    ctx: PostContext<'_>,
    req: request::ReslockUnlockInventoryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::Reslock {
            kind: ReslockKind::UnlockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        })
        .await
}

pub(crate) async fn reslock_lock_consumable(
    ctx: PostContext<'_>,
    req: request::ReslockLockConsumableRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::Reslock {
            kind: ReslockKind::LockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        })
        .await
}

pub(crate) async fn reslock_unlock_consumable(
    ctx: PostContext<'_>,
    req: request::ReslockUnlockConsumableRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::Reslock {
            kind: ReslockKind::UnlockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        })
        .await
}

pub(crate) async fn get_voucher_detail(
    ctx: PostContext<'_>,
    req: request::GetVoucherDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotVoucherDetail {
            item_id: req.item_id,
        })
        .await
}

pub(crate) async fn get_char_gacha_voucher_detail(
    ctx: PostContext<'_>,
    req: request::VoucherCharDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotCharGachaInfo {
            item_id: req.item_id,
        })
        .await
}

pub(crate) async fn get_material_voucher_detail(
    ctx: PostContext<'_>,
    req: request::VoucherItemDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotMaterialInfo {
            item_id: req.item_id,
        })
        .await
}

pub(crate) async fn voucher_gacha(
    ctx: PostContext<'_>,
    req: request::VoucherGachaDetailRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotVoucherGacha {
            item_id: req.item_id,
            inst_id: req.inst_id,
            char_id: req.char_id,
        })
        .await
}

pub(crate) async fn use_char_gacha_voucher(
    ctx: PostContext<'_>,
    req: request::UseCharGachaVoucherRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotUseCharVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
        })
        .await
}

pub(crate) async fn use_material_voucher(
    ctx: PostContext<'_>,
    req: request::UseMaterialVoucherRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotUseMaterialVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
            count: req.count,
        })
        .await
}

pub(crate) async fn use_full_potential_item(
    ctx: PostContext<'_>,
    req: request::UseFullPotentialItemRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotUseFullPotential {
            item_id: req.item_id,
            char_inst_id: req.char_inst_id,
        })
        .await
}

pub(crate) async fn use_option_voucher(
    ctx: PostContext<'_>,
    req: request::UseOptionalVoucherRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::DepotUseOptionVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
            voucher_count: req.voucher_count,
            choices: req.choices,
        })
        .await
}
