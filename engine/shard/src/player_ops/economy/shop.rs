mod worker;

player_operation! { |uid, now|
    ShopList { kind: dtnext_rules::ShopListKind } [Ordinary] => shop_list(kind);
}

player_operation! {
    ShopPurchaseState { good_id_map: serde_json::Value }
    [Skip] |worker, uid, now| worker.shop_purchase_state(uid, good_id_map,now)
}

player_operation! {
    ShopCashPurchaseResult {}
    [Skip] |worker, uid, _now| worker.shop_cash_purchase_result(uid)
}

player_operation! {
    ShopCheckForbidden {}
    [Skip] |worker, uid, _now| worker.shop_check_forbidden(uid)
}

player_operation! { |uid, now|
    ShopDecomposePotential { classic: bool, char_inst_ids: Vec<String> } [Ordinary] =>
        shop_decompose_potential(classic, &char_inst_ids);
    ShopUseVoucherSkin {
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
    } [Ordinary] =>
        shop_use_voucher_skin(&good_id, skin_id.as_deref(), item_id.as_deref(), inst_id);
    TemplateShopGetGoodList { shop_id: String } [Ordinary] => template_shop_get_good_list(&shop_id);
}
