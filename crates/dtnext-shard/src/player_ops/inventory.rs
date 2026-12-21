mod worker;

use crate::persist;

player_operation! {
    BuyAp {}
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_BUY_AP, |player, package| {
            player.buy_ap_response(now, package)
        })
}

player_operation! {
    ExchangeDiamondShard { count: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_EXCHANGE_DIAMOND_SHARD, |player, package| {
            player.exchange_diamond_shard_response(count, package)
        })
}

player_operation! {
    UseItems { items: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_USE_ITEMS, |player, package| {
            player.use_items_response(&items, now, package)
        })
}

player_operation! {
    Reslock {
        kind: dtnext_rules::ReslockKind,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
    }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_RESLOCK, |player, package| {
            player.reslock_response(kind, &item_id, inst_id.as_deref(), count, now, package)
        })
}

player_operation! {
    DepotVoucherDetail { item_id: String }
    [Skip] |worker, uid, now| worker.depot_voucher_detail(uid, now, &item_id)
}

player_operation! {
    DepotCharGachaInfo { item_id: String }
    [Skip] |worker, uid, _now|
        worker.depot_voucher_info(uid, &item_id, dtnext_rules::char_info_json)
}

player_operation! {
    DepotMaterialInfo { item_id: String }
    [Skip] |worker, uid, _now|
        worker.depot_voucher_info(uid, &item_id, dtnext_rules::depot::material_info_json_with_table)
}

player_operation! {
    DepotVoucherGacha { item_id: String, inst_id: Option<String>, char_id: String }
    [Ordinary] |worker, uid, now|
        worker.depot_voucher_gacha(uid, now, &item_id, inst_id.as_deref(), &char_id)
}

player_operation! {
    DepotUseCharVoucher { item_id: String, inst_id: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.depot_use_char_voucher(uid, now, &item_id, inst_id.as_deref())
}

player_operation! {
    DepotUseMaterialVoucher { item_id: String, inst_id: Option<String>, count: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.depot_use_material_voucher(uid, now, &item_id, inst_id.as_deref(), count)
}

player_operation! {
    DepotUseFullPotential { item_id: String, char_inst_id: Option<i64> }
    [Ordinary] |worker, uid, now| worker.depot_use_full_potential(uid, now, &item_id, char_inst_id)
}

player_operation! {
    DepotUseOptionVoucher {
        item_id: String,
        inst_id: Option<String>,
        voucher_count: Option<i64>,
        choices: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.depot_use_option_voucher(
            uid,
            now,
            &item_id,
            inst_id.as_deref(),
            voucher_count,
            &choices,
        )
}
