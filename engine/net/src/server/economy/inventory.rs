use dtnext_rules::ReslockKind;
use dtnext_shard::player_ops::inventory::{self, Reslock};

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

crate::server::bindings::forward_commands! {
    inventory => [inventory];
    [Reslock { kind = ReslockKind, inst_id = None }] {
        reslock_lock_inventory as LockInventory,
        reslock_unlock_inventory as UnlockInventory,
    }
    [Reslock { kind = ReslockKind }] {
        reslock_lock_consumable as LockConsumable,
        reslock_unlock_consumable as UnlockConsumable,
    }
    [inventory] {
        get_voucher_detail as DepotVoucherDetail,
        use_full_potential_item as DepotUseFullPotential,
        get_char_gacha_voucher_detail as DepotCharGachaInfo,
        get_material_voucher_detail as DepotMaterialInfo,
        voucher_gacha as DepotVoucherGacha,
        use_char_gacha_voucher as DepotUseCharVoucher,
        use_material_voucher as DepotUseMaterialVoucher,
        use_option_voucher as DepotUseOptionVoucher,
    }
}
