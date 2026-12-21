use dtnext_rules::vec_break::{BattleMode, Version as VecBreakVersion};

player_operation! { |uid, now|
    VecBreakSeasonRecord {} [Ordinary] => vec_break_season_record();
    VecBreakChangeBuff { activity_id: String, buff_list: Vec<String> } [Ordinary] =>
        vec_break_change_buff(&activity_id, &buff_list);
    VecBreakSetDefend {
        version: VecBreakVersion,
        activity_id: String,
        stage_id: String,
        squad_slots: serde_json::Value,
    } [Ordinary] =>
        vec_break_set_defend(version, &activity_id, &stage_id, &squad_slots);
    VecBreakDefendStart { activity_id: String, stage_id: String, squad: serde_json::Value } [Ordinary] =>
        vec_break_start(Some((&activity_id, BattleMode::Defense)), &stage_id, &squad, &serde_json::Value::Null);
    VecBreakDefendFinish { data: String, battle_data: serde_json::Value } [Ordinary] =>
        vec_break_finish(Some(BattleMode::Defense), &data, &battle_data);
    VecBreakOffenseStart {
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
    } [Ordinary] =>
        vec_break_start(Some((&activity_id, BattleMode::Offense)), &stage_id, &squad, &assist_char);
    VecBreakOffenseFinish { data: String, battle_data: serde_json::Value } [Ordinary] =>
        vec_break_finish(Some(BattleMode::Offense), &data, &battle_data);
    VecBreakOriginalStart {
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
    } [Ordinary] =>
        vec_break_start(None, &stage_id, &squad, &assist_char);
    VecBreakOriginalFinish { data: String, battle_data: serde_json::Value } [Ordinary] =>
        vec_break_finish(None, &data, &battle_data);
}
