player_operation! {
    TowerCreateGame { tower: String, is_hard: bool }
    [Ordinary] |worker, uid, now| worker.tower_create_game(uid, now, &tower, is_hard)
}

player_operation! {
    TowerInitGodCard { god_card_id: String }
    [Ordinary] |worker, uid, now| worker.tower_init_god_card(uid, now, &god_card_id)
}

player_operation! {
    TowerInitGame { strategy: String, tactical: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.tower_init_game(uid, now, &strategy, &tactical)
}

player_operation! {
    TowerInitCard {
        slots: serde_json::Value,
        assist: serde_json::Value,
        resolved_assists: Vec<serde_json::Value>,
    }
    [Ordinary] |worker, uid, now|
        worker.tower_init_card(uid, now, &slots, &assist, &resolved_assists)
}

player_operation! {
    TowerBattleStart { stage_id: String }
    [Ordinary] |worker, uid, now| worker.tower_battle_start(uid, now, &stage_id)
}

player_operation! {
    TowerBattleFinish { data: String }
    [Ordinary] |worker, uid, now| worker.tower_battle_finish(uid, now, &data)
}

player_operation! {
    TowerRecruit { group_id: String, char_id: String, give_up: bool }
    [Ordinary] |worker, uid, now| worker.tower_recruit(uid, now, &group_id, &char_id, give_up)
}

player_operation! {
    TowerChooseSubGodCard { sub_god_card_id: String }
    [Ordinary] |worker, uid, now| worker.tower_choose_sub_god_card(uid, now, &sub_god_card_id)
}

player_operation! {
    TowerSettleGame {}
    [Ordinary] |worker, uid, now| worker.tower_settle_game(uid, now)
}

player_operation! {
    TowerLayerReward { tower: Option<String>, layers: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.tower_layer_reward(uid, now, tower.as_deref(), &layers)
}

player_operation! {
    TowerSeasonMissionAward { mission_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.tower_season_mission_award(uid, now, &mission_ids)
}

player_operation! {
    TowerSweepGame {
        tower: Option<String>,
        is_hard: Option<bool>,
        item_id: Option<String>,
        inst_ids: Vec<i64>,
    }
    [Ordinary] |worker, uid, now|
        worker.tower_sweep_game(uid, now, tower.as_deref(), is_hard, item_id.as_deref(), &inst_ids)
}
