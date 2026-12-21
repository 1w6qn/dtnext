mod worker;

use dtnext_rules::gacha::Draw;

player_operation! { |uid, now|
    GachaAdvanced { pool_id: String, use_tkt: i64, item_id: Option<String> } [Ordinary] =>
        draw_advanced(&pool_id, use_tkt, Draw::Single(item_id.as_deref()));
    GachaTenAdvanced { pool_id: String, use_tkt: i64, item_list: Vec<(String, i64)> } [Ordinary] =>
        draw_advanced(&pool_id, use_tkt, Draw::Ten(&item_list));
}

player_operation! {
    GachaPoolDetail { pool_id: String, group_type: Option<i64> }
    [Skip] |worker, uid, _now| worker.gacha_pool_detail(uid, &pool_id, group_type)
}

player_operation! { |uid, now|
    GachaChoosePoolUp { pool_id: String, choose_char: serde_json::Value } [Ordinary] =>
        gacha_choose_pool_up(&pool_id, &choose_char);
    GachaFreeChar { pool_id: String } [Ordinary] => gacha_free_char(&pool_id);
}
