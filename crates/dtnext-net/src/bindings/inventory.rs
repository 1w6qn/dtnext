use dtnext_contract::request;
use dtnext_shard::player_ops;

use super::PlayerResponse;
use crate::server::PostContext;
use dtnext_rules::ReslockKind;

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
    get_char_gacha_voucher_detail(request::VoucherCharDetailRequest =>
        player_ops::inventory::DepotCharGachaInfo { item_id });
    get_material_voucher_detail(request::VoucherItemDetailRequest =>
        player_ops::inventory::DepotMaterialInfo { item_id });
    voucher_gacha(request::VoucherGachaDetailRequest =>
        player_ops::inventory::DepotVoucherGacha { item_id, inst_id, char_id });
    use_char_gacha_voucher(request::UseCharGachaVoucherRequest =>
        player_ops::inventory::DepotUseCharVoucher { item_id, inst_id });
    use_material_voucher(request::UseMaterialVoucherRequest =>
        player_ops::inventory::DepotUseMaterialVoucher { item_id, inst_id, count });
    use_full_potential_item(request::UseFullPotentialItemRequest =>
        player_ops::inventory::DepotUseFullPotential { item_id, char_inst_id });
    use_option_voucher(request::UseOptionalVoucherRequest =>
        player_ops::inventory::DepotUseOptionVoucher { item_id, inst_id, voucher_count, choices });
}
