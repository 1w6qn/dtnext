mod worker;

use crate::persist;

player_operation! { |uid, now|
    BuyAp {} [Ordinary] =>
        commit_user_request_checked(persist::OP_BUY_AP, |player, package|
            player.buy_ap_response(now, package));
    ExchangeDiamondShard { count: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_EXCHANGE_DIAMOND_SHARD, |player, package|
            player.exchange_diamond_shard_response(count, package));
    UseItems { items: serde_json::Value } [Ordinary] =>
        commit_event_request(persist::OP_USE_ITEMS, |player, package|
            player.use_items_response(&items, now, package));
    Reslock {
        kind: dtnext_rules::ReslockKind,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_RESLOCK, |player, package|
            player.reslock_response(kind, &item_id, inst_id.as_deref(), count, now, package));
    DepotVoucherDetail { item_id: String } [Skip] => depot_voucher_detail(&item_id);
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

player_operation! { |uid, now|
    DepotVoucherGacha { item_id: String, inst_id: Option<String>, char_id: String } [Ordinary] =>
        depot_voucher_gacha(&item_id, inst_id.as_deref(), &char_id);
    DepotUseCharVoucher { item_id: String, inst_id: Option<String> } [Ordinary] =>
        depot_use_char_voucher(&item_id, inst_id.as_deref());
    DepotUseMaterialVoucher { item_id: String, inst_id: Option<String>, count: Option<i64> } [Ordinary] =>
        depot_use_material_voucher(&item_id, inst_id.as_deref(), count);
    DepotUseFullPotential { item_id: String, char_inst_id: Option<i64> } [Ordinary] =>
        depot_use_full_potential(&item_id, char_inst_id);
    DepotUseOptionVoucher {
        item_id: String,
        inst_id: Option<String>,
        voucher_count: Option<i64>,
        choices: serde_json::Value,
    } [Ordinary] =>
        depot_use_option_voucher(&item_id, inst_id.as_deref(), voucher_count, &choices);
}
