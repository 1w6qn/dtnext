player_operation! { |uid, now|
    CrisisGetInfo {} [Skip] => crisis_get_info();
    CrisisBattleStart {
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
    } [Ordinary] =>
        crisis_battle_start(&stage_id, rune, used_assist, stage_type, start_ts);
    CrisisBattleFinish { data: String } [Skip] => crisis_battle_finish(&data);
    CrisisChallengeReward {
        season_id: String,
        task_id: Option<String>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
    } [Ordinary] =>
        crisis_challenge_reward(&season_id, task_id.as_deref(), point_id, claim_all, stage_type);
    CrisisGetGoodList {} [Skip] => crisis_get_good_list();
    CrisisBuyGoods { good_id: String, count: i64, perm: Option<i64> } [Ordinary] =>
        crisis_buy_goods(&good_id, count, perm);
    CrisisGetAllItems {} [Skip] => crisis_get_all_items();
    CrisisUnlockMapRank { map_id: String, level: Option<i64> } [Ordinary] =>
        crisis_unlock_map_rank(&map_id, level);
    CrisisUnlockRune { season_id: String, stage_id: Option<String>, rune_ids: Vec<String> } [Ordinary] =>
        crisis_unlock_rune(&season_id, stage_id.as_deref(), &rune_ids);
    CrisisV2GetInfo {} [Skip] => crisis_v2_get_info();
    CrisisV2BattleStart {
        map_id: String,
        rune_slots: Vec<String>,
        squad: serde_json::Value,
        assist: serde_json::Value,
    } [Ordinary] =>
        crisis_v2_battle_start(&map_id, &rune_slots, &squad, &assist);
    CrisisV2BattleFinish { encrypted: String, battle_data: serde_json::Value } [Ordinary] =>
        crisis_v2_battle_finish(&encrypted, &battle_data);
}

player_operation! {
    CrisisV2GetSnapshot {}
    [Skip] |worker, uid, _now| worker.crisis_v2_get_snapshot(uid)
}

player_operation! { |uid, now|
    CrisisV2GetGoodList {} [Skip] => crisis_v2_get_good_list();
    CrisisV2BuyGood { good_id: String, count: i64, perm: Option<i64> } [Ordinary] =>
        crisis_v2_buy_good(&good_id, count, perm);
    CrisisV2ConfirmMissions { map_id: Option<String>, missions: serde_json::Value } [Ordinary] =>
        crisis_v2_confirm_missions(map_id.as_deref(), missions);
}
