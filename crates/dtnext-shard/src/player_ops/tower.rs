player_operation! { |uid, now|
    TowerCreateGame { tower: String, is_hard: bool } [Ordinary] => tower_create_game(&tower, is_hard);
    TowerInitGodCard { god_card_id: String } [Ordinary] => tower_init_god_card(&god_card_id);
    TowerInitGame { strategy: String, tactical: serde_json::Value } [Ordinary] =>
        tower_init_game(&strategy, &tactical);
    TowerInitCard {
        slots: serde_json::Value,
        assist: serde_json::Value,
        resolved_assists: Vec<serde_json::Value>,
    } [Ordinary] =>
        tower_init_card(&slots, &assist, &resolved_assists);
    TowerBattleStart { stage_id: String } [Ordinary] => tower_battle_start(&stage_id);
    TowerBattleFinish { data: String } [Ordinary] => tower_battle_finish(&data);
    TowerRecruit { group_id: String, char_id: String, give_up: bool } [Ordinary] =>
        tower_recruit(&group_id, &char_id, give_up);
    TowerChooseSubGodCard { sub_god_card_id: String } [Ordinary] => tower_choose_sub_god_card(&sub_god_card_id);
    TowerSettleGame {} [Ordinary] => tower_settle_game();
    TowerLayerReward { tower: Option<String>, layers: serde_json::Value } [Ordinary] =>
        tower_layer_reward(tower.as_deref(), &layers);
    TowerSeasonMissionAward { mission_ids: Vec<String> } [Ordinary] => tower_season_mission_award(&mission_ids);
    TowerSweepGame {
        tower: Option<String>,
        is_hard: Option<bool>,
        item_id: Option<String>,
        inst_ids: Vec<i64>,
    } [Ordinary] =>
        tower_sweep_game(tower.as_deref(), is_hard, item_id.as_deref(), &inst_ids);
}
