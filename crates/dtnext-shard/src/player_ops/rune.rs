mod worker;

player_operation! {
    /// 初代危机合约使用独立开战凭证。
    RuneArchiveBattleStart { request: dtnext_contract::request::RuneStartBattleRequest }
    [Skip] |worker, uid, now| worker.rune_archive_start(uid, now, &request)
}

player_operation! {
    RuneArchiveBattleFinish { data: Option<String> }
    [Skip] |worker, uid, now| worker.rune_archive_finish(uid, now, data.as_deref())
}

player_operation! {
    RecalRuneBattleStart { season_id: String, stage_id: String, runes: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.recal_rune_battle_start(uid, now, &season_id, &stage_id, &runes)
}

player_operation! {
    RecalRuneBattleFinish { data: Option<String> }
    [Ordinary] |worker, uid, now| worker.recal_rune_battle_finish(uid, now, data.as_deref())
}

player_operation! {
    RecalRuneSeasonReward { season_id: String, reward_type: i64 }
    [Ordinary] |worker, uid, now|
        worker.recal_rune_gain_season_reward(uid, now, &season_id, reward_type)
}
