mod worker;

player_operation! { |uid, now|
    /// 初代危机合约使用独立开战凭证。
    RuneArchiveBattleStart { request: dtnext_contract::request::RuneStartBattleRequest } [Skip] =>
        rune_archive_start(&request);
    RuneArchiveBattleFinish { data: Option<String> } [Skip] => rune_archive_finish(data.as_deref());
    RecalRuneBattleStart { season_id: String, stage_id: String, runes: Vec<String> } [Ordinary] =>
        recal_rune_battle_start(&season_id, &stage_id, &runes);
    RecalRuneBattleFinish { data: Option<String> } [Ordinary] => recal_rune_battle_finish(data.as_deref());
    RecalRuneSeasonReward { season_id: String, reward_type: i64 } [Ordinary] =>
        recal_rune_gain_season_reward(&season_id, reward_type);
}
