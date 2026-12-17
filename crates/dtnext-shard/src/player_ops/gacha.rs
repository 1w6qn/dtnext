mod worker;

player_operation! {
    GachaAdvanced { pool_id: String, use_tkt: i64, item_id: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.gacha_advanced(uid, now, &pool_id, use_tkt, item_id.as_deref())
}

player_operation! {
    GachaTenAdvanced { pool_id: String, use_tkt: i64, item_list: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.gacha_ten_advanced(uid, now, &pool_id, use_tkt, &item_list)
}

player_operation! {
    GachaPoolDetail { pool_id: String, group_type: Option<i64> }
    [Skip] |worker, uid, _now| worker.gacha_pool_detail(uid, &pool_id, group_type)
}

player_operation! {
    GachaChoosePoolUp { pool_id: String, choose_char: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.gacha_choose_pool_up(uid, now, &pool_id, &choose_char)
}

player_operation! {
    GachaFreeChar { pool_id: String }
    [Ordinary] |worker, uid, now| worker.gacha_free_char(uid, now, &pool_id)
}
