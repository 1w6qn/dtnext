mod worker;

player_operation! { |uid, now|
    CampaignBreakReward { stage_id: String, index_list: Vec<i64> } [Ordinary] =>
        campaign_break_reward(&stage_id, &index_list);
    CampaignExMissionReward { mission_id: String } [Ordinary] => campaign_ex_mission_reward(&mission_id);
    CampaignBattleSweep { stage_id: String, item_id: String, inst_id: Option<i64> } [Ordinary] =>
        campaign_battle_sweep(&stage_id, &item_id, inst_id);
    CampaignV2BattleStart {
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
    } [Ordinary] =>
        campaign_v2_battle_start(
            stage_id.as_deref(),
            start_ts,
            use_practice_ticket,
            &squad,
            assist_friend.as_deref(),
            provider_uid.as_deref(),
            provider_is_friend,
            is_replay,
        );
    CampaignV2BattleFinish { data: Option<String> } [Ordinary] => campaign_v2_battle_finish(data.as_deref());
}
