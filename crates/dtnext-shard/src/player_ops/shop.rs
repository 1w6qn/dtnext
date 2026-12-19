mod worker;

player_operation! {
    ShopList { kind: String, char_id_list: Option<Vec<String>> }
    [Ordinary] |worker, uid, now| worker.shop_list(uid, now, &kind, char_id_list)
}

player_operation! {
    ShopPurchaseState { good_id_map: Option<serde_json::Value> }
    [Skip] |worker, uid, now| worker.shop_purchase_state(uid, good_id_map, now)
}

player_operation! {
    ShopCashPurchaseResult {}
    [Skip] |worker, uid, _now| worker.shop_cash_purchase_result(uid)
}

player_operation! {
    ShopCheckForbidden {}
    [Skip] |worker, uid, _now| worker.shop_check_forbidden(uid)
}

player_operation! {
    ShopDecomposePotential { classic: bool, char_inst_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.shop_decompose_potential(uid, now, classic, &char_inst_ids)
}

player_operation! {
    ShopUseVoucherSkin {
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
    }
    [Ordinary] |worker, uid, now|
        worker.shop_use_voucher_skin(
            uid,
            now,
            &good_id,
            skin_id.as_deref(),
            item_id.as_deref(),
            inst_id,
        )
}

player_operation! {
    TemplateShopGetGoodList { shop_id: String }
    [Ordinary] |worker, uid, now| worker.template_shop_get_good_list(uid, now, &shop_id)
}
