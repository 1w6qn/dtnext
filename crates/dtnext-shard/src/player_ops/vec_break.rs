use dtnext_rules::vec_break::{BattleMode, Version as VecBreakVersion};

player_operation! {
    VecBreakSeasonRecord {}
    [Ordinary] |worker, uid, now| worker.vec_break_season_record(uid, now)
}

player_operation! {
    VecBreakChangeBuff { activity_id: String, buff_list: Vec<String> }
    [Ordinary] |worker, uid, now| worker.vec_break_change_buff(uid, now, &activity_id, &buff_list)
}

player_operation! {
    VecBreakSetDefend {
        version: VecBreakVersion,
        activity_id: String,
        stage_id: String,
        squad_slots: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.vec_break_set_defend(uid, now, version, &activity_id, &stage_id, &squad_slots)
}

player_operation! {
    VecBreakDefendStart { activity_id: String, stage_id: String, squad: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.vec_break_start(uid, now, &activity_id, &stage_id, &squad, None)
}

player_operation! {
    VecBreakDefendFinish { data: String, battle_data: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.vec_break_finish(uid, now, Some(BattleMode::Defense), &data, &battle_data)
}

player_operation! {
    VecBreakOffenseStart {
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.vec_break_start(uid, now, &activity_id, &stage_id, &squad, Some(&assist_char))
}

player_operation! {
    VecBreakOffenseFinish { data: String, battle_data: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.vec_break_finish(uid, now, Some(BattleMode::Offense), &data, &battle_data)
}

player_operation! {
    VecBreakOriginalStart {
        stage_id: String,
        squad: serde_json::Value,
        assist_char: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.vec_break_original_start(uid, now, &stage_id, &squad, &assist_char)
}

player_operation! {
    VecBreakOriginalFinish { data: String, battle_data: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.vec_break_finish(uid, now, None, &data, &battle_data)
}
