player_operation! {
    CrisisGetInfo {}
    [Skip] |worker, uid, now| worker.crisis_get_info(uid, now)
}

player_operation! {
    CrisisBattleStart {
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
    }
    [Ordinary] |worker, uid, now|
        worker.crisis_battle_start(uid, now, &stage_id, rune, used_assist, stage_type, start_ts)
}

player_operation! {
    CrisisBattleFinish { data: String }
    [Skip] |worker, uid, now| worker.crisis_battle_finish(uid, now, &data)
}

player_operation! {
    CrisisChallengeReward {
        season_id: String,
        task_id: Option<String>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
    }
    [Ordinary] |worker, uid, now|
        worker.crisis_challenge_reward(
            uid,
            now,
            &season_id,
            task_id.as_deref(),
            point_id,
            claim_all,
            stage_type,
        )
}

player_operation! {
    CrisisGetGoodList {}
    [Skip] |worker, uid, now| worker.crisis_get_good_list(uid, now)
}

player_operation! {
    CrisisBuyGoods { good_id: String, count: i64, perm: Option<i64> }
    [Ordinary] |worker, uid, now| worker.crisis_buy_goods(uid, now, &good_id, count, perm)
}

player_operation! {
    CrisisGetAllItems {}
    [Skip] |worker, uid, now| worker.crisis_get_all_items(uid, now)
}

player_operation! {
    CrisisUnlockMapRank { map_id: String, level: Option<i64> }
    [Ordinary] |worker, uid, now| worker.crisis_unlock_map_rank(uid, now, &map_id, level)
}

player_operation! {
    CrisisUnlockRune { season_id: String, stage_id: Option<String>, rune_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.crisis_unlock_rune(uid, now, &season_id, stage_id.as_deref(), &rune_ids)
}

player_operation! {
    CrisisV2GetInfo {}
    [Skip] |worker, uid, now| worker.crisis_v2_get_info(uid, now)
}

player_operation! {
    CrisisV2BattleStart {
        map_id: String,
        rune_slots: Vec<String>,
        squad: serde_json::Value,
        assist: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.crisis_v2_battle_start(uid, now, &map_id, &rune_slots, &squad, &assist)
}

player_operation! {
    CrisisV2BattleFinish { encrypted: String, battle_data: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.crisis_v2_battle_finish(uid, now, &encrypted, &battle_data)
}

player_operation! {
    CrisisV2GetSnapshot {}
    [Skip] |worker, uid, _now| worker.crisis_v2_get_snapshot(uid)
}

player_operation! {
    CrisisV2GetGoodList {}
    [Skip] |worker, uid, now| worker.crisis_v2_get_good_list(uid, now)
}

player_operation! {
    CrisisV2BuyGood { good_id: String, count: i64, perm: Option<i64> }
    [Ordinary] |worker, uid, now| worker.crisis_v2_buy_good(uid, now, &good_id, count, perm)
}

player_operation! {
    CrisisV2ConfirmMissions { map_id: Option<String>, missions: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.crisis_v2_confirm_missions(uid, now, map_id.as_deref(), missions)
}
