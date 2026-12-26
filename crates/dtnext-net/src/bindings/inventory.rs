use dtnext_rules::ReslockKind;
use dtnext_shard::player_ops::inventory;

use super::PlayerResponse;
use crate::server::PostContext;

crate::bindings::forward_commands! {
    inventory => [inventory] {
        reslock_lock_inventory(req) => inventory::Reslock {
            kind: ReslockKind::LockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        };
        reslock_unlock_inventory(req) => inventory::Reslock {
            kind: ReslockKind::UnlockInventory,
            item_id: req.item_id,
            inst_id: None,
            count: req.count,
        };
        reslock_lock_consumable(req) => inventory::Reslock {
            kind: ReslockKind::LockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        };
        reslock_unlock_consumable(req) => inventory::Reslock {
            kind: ReslockKind::UnlockConsumable,
            item_id: req.item_id,
            inst_id: Some(req.inst_id),
            count: req.count,
        };
        get_voucher_detail(req) => inventory::DepotVoucherDetail { item_id: req.item_id };
        use_full_potential_item(req) => inventory::DepotUseFullPotential {
            item_id: req.item_id,
            char_inst_id: req.char_inst_id,
        };
    };
    [inventory] {
        get_char_gacha_voucher_detail as DepotCharGachaInfo,
        get_material_voucher_detail as DepotMaterialInfo,
        voucher_gacha as DepotVoucherGacha,
        use_char_gacha_voucher as DepotUseCharVoucher,
        use_material_voucher as DepotUseMaterialVoucher,
        use_option_voucher as DepotUseOptionVoucher,
    }
}
