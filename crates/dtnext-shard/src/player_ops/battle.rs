mod worker;

pub struct NativeQuestAssist {
    pub request_key: String,
    pub stale: bool,
    pub build: Option<dtnext_rules::battle::journey::BorrowedOperator>,
}

player_operation! {
    QuestAssistContext { squad_id: Option<String> }
    [Skip] |worker, uid, _now| worker.quest_assist_context(uid, squad_id.as_deref())
}

player_operation! {
    QuestCharProfessions { char_ids: Vec<String> }
    [Skip] |worker, _uid, _now| worker.quest_char_professions(&char_ids)
}

player_operation! {
    QuestBattleStart {
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        native_assist: Option<NativeQuestAssist>,
        is_replay: bool,
        is_retro: bool,
        six_star_tags: Option<Vec<String>>,
        auto_deploy: Option<dtnext_rules::battle::continuous::AutoDeploy>,
    }
    [Ordinary] |worker, uid, now|
        worker.quest_battle_start(
            uid,
            now,
            stage_id.as_deref(),
            start_ts,
            use_practice_ticket,
            &squad,
            assist_friend.as_deref(),
            provider_uid.as_deref(),
            provider_is_friend,
            native_assist.as_ref(),
            is_replay,
            is_retro,
            six_star_tags.as_deref(),
            None,
            auto_deploy,
        )
}

player_operation! {
    QuestBattleContinue { data: String, battle_data: Option<serde_json::Value> }
    [Ordinary] |worker, uid, now|
        worker.quest_battle_finish(uid, now, Some(&data), None, battle_data.as_ref(), false, true)
}

player_operation! {
    QuestBattleFinish {
        data: Option<String>,
        battle_data: Option<serde_json::Value>,
        lone_trail_entry: bool,
    }
    [Ordinary] |worker, uid, now|
        worker.quest_battle_finish(
            uid,
            now,
            data.as_deref(),
            None,
            battle_data.as_ref(),
            lone_trail_entry,
            false,
        )
}

player_operation! {
    CharBuildAddonBattleStart {
        char_id: String,
        stage_id: Option<String>,
        squad: serde_json::Value,
    }
    [Ordinary] |worker, uid, now|
        worker.char_build_addon_battle_start(uid, now, &char_id, stage_id.as_deref(), &squad)
}

player_operation! {
    CharBuildAddonBattleFinish { data: Option<String> }
    [Ordinary] |worker, uid, now| worker.char_build_addon_battle_finish(uid, now, data.as_deref())
}

player_operation! {
    QuestGetBattleReplay { stage_id: String }
    [Skip] |worker, uid, _now| worker.quest_get_battle_replay(uid, &stage_id)
}

player_operation! {
    QuestSaveBattleReplay { battle_id: String, battle_replay: String }
    [Ordinary] |worker, uid, now|
        worker.quest_save_battle_replay(uid, now, &battle_id, &battle_replay)
}

player_operation! {
    TrainingGroundBattleStart { stage_id: Option<String> }
    [Ordinary] |worker, uid, now| worker.training_ground_battle_start(uid, now, stage_id.as_deref())
}

player_operation! {
    TrainingGroundBattleFinish { data: Option<String>, is_cheat: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.training_ground_battle_finish(uid, now, data.as_deref(), is_cheat.as_deref())
}
