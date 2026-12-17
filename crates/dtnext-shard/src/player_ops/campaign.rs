mod worker;

player_operation! {
    CampaignBreakReward { stage_id: String, index_list: Vec<i64> }
    [Ordinary] |worker, uid, now| worker.campaign_break_reward(uid, now, &stage_id, &index_list)
}

player_operation! {
    CampaignExMissionReward { mission_id: String }
    [Ordinary] |worker, uid, now| worker.campaign_ex_mission_reward(uid, now, &mission_id)
}

player_operation! {
    CampaignBattleSweep { stage_id: String, item_id: String, inst_id: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.campaign_battle_sweep(uid, now, &stage_id, &item_id, inst_id)
}

player_operation! {
    CampaignV2BattleStart {
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
    }
    [Ordinary] |worker, uid, now|
        worker.campaign_v2_battle_start(
            uid,
            now,
            stage_id.as_deref(),
            start_ts,
            use_practice_ticket,
            &squad,
            assist_friend.as_deref(),
            provider_uid.as_deref(),
            provider_is_friend,
            is_replay,
        )
}

player_operation! {
    CampaignV2BattleFinish { data: Option<String> }
    [Ordinary] |worker, uid, now| worker.campaign_v2_battle_finish(uid, now, data.as_deref())
}
