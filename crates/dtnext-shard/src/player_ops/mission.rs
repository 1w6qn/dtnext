mod worker;

player_operation! {
    ConfirmMission { mission_id: String }
    [SocialOnly] |worker, uid, now| worker.confirm_mission(uid, now, &mission_id)
}

player_operation! {
    ConfirmMissionList { mission_ids: Vec<String> }
    [SocialOnly] |worker, uid, now| worker.confirm_mission_list(uid, now, &mission_ids)
}

player_operation! {
    AutoConfirmMissions { mission_type: String }
    [SocialOnly] |worker, uid, now| worker.auto_confirm_missions(uid, now, &mission_type)
}

player_operation! {
    ConfirmMissionGroup { mission_group_id: String }
    [SocialOnly] |worker, uid, now| worker.confirm_mission_group(uid, now, &mission_group_id)
}

player_operation! {
    /// 客户端抓包 R-1786877191677-0085 使用 missionIds。任务与任务组分别按各自的 ID 领取。
    ConfirmMultiGroupMissionList { mission_ids: Vec<String>, mission_group_ids: Vec<String> }
    [SocialOnly] |worker, uid, now|
        worker.confirm_multi_group_mission_list(uid, now, &mission_ids, &mission_group_ids)
}

player_operation! {
    ExchangeMissionRewards { target_rewards_id: String }
    [SocialOnly] |worker, uid, now| worker.exchange_mission_rewards(uid, now, &target_rewards_id)
}
