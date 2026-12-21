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
    get_voucher_detail(req: request::GetVoucherDetailRequest) =>
        player_ops::inventory::DepotVoucherDetail { item_id: req.item_id };
    get_char_gacha_voucher_detail(req: request::VoucherCharDetailRequest) =>
        player_ops::inventory::DepotCharGachaInfo { item_id: req.item_id };
    get_material_voucher_detail(req: request::VoucherItemDetailRequest) =>
        player_ops::inventory::DepotMaterialInfo { item_id: req.item_id };
    voucher_gacha(req: request::VoucherGachaDetailRequest) =>
        player_ops::inventory::DepotVoucherGacha {
            item_id: req.item_id,
            inst_id: req.inst_id,
            char_id: req.char_id,
        };
    use_char_gacha_voucher(req: request::UseCharGachaVoucherRequest) =>
        player_ops::inventory::DepotUseCharVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
        };
    use_material_voucher(req: request::UseMaterialVoucherRequest) =>
        player_ops::inventory::DepotUseMaterialVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
            count: req.count,
        };
    use_full_potential_item(req: request::UseFullPotentialItemRequest) =>
        player_ops::inventory::DepotUseFullPotential {
            item_id: req.item_id,
            char_inst_id: req.char_inst_id,
        };
    use_option_voucher(req: request::UseOptionalVoucherRequest) =>
        player_ops::inventory::DepotUseOptionVoucher {
            item_id: req.item_id,
            inst_id: req.inst_id,
            voucher_count: req.voucher_count,
            choices: req.choices,
        };
}
