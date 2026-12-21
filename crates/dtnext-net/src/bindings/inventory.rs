use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use dtnext_rules::ReslockKind;

crate::bindings::forward_commands! {
    inventory;
    [player_ops::inventory] {
        get_char_gacha_voucher_detail as DepotCharGachaInfo,
        get_material_voucher_detail as DepotMaterialInfo, voucher_gacha as DepotVoucherGacha,
        use_char_gacha_voucher as DepotUseCharVoucher,
        use_material_voucher as DepotUseMaterialVoucher,
        use_option_voucher as DepotUseOptionVoucher,
    }
}

crate::bindings::player_commands! {
    reslock_lock_inventory(req: request::ReslockLockInventoryRequest) =>
        player_ops::inventory::Reslock {
            kind: ReslockKind::LockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        };
    reslock_unlock_inventory(req: request::ReslockUnlockInventoryRequest) =>
        player_ops::inventory::Reslock {
            kind: ReslockKind::UnlockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        };
    reslock_lock_consumable(req: request::ReslockLockConsumableRequest) =>
        player_ops::inventory::Reslock {
            kind: ReslockKind::LockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        };
    reslock_unlock_consumable(req: request::ReslockUnlockConsumableRequest) =>
        player_ops::inventory::Reslock {
            kind: ReslockKind::UnlockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        };
    get_voucher_detail(request::GetVoucherDetailRequest => player_ops::inventory::DepotVoucherDetail { item_id });
    use_full_potential_item(request::UseFullPotentialItemRequest =>
        player_ops::inventory::DepotUseFullPotential { item_id, char_inst_id });
}
