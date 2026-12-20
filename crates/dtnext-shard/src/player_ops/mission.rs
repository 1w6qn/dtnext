mod worker;

use crate::persist;

player_operation! {
    ConfirmMission { mission_id: String }
    [SocialOnly] |worker, uid, now| worker.confirm_mission(uid, now, &mission_id)
}

player_operation! {
    ConfirmMissionList { mission_ids: Vec<String> }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(uid, now, persist::OP_CONFIRM_MISSION_LIST, |player, package| {
            player.confirm_mission_list_response(now, &mission_ids, package)
        })
}

player_operation! {
    AutoConfirmMissions { mission_type: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(uid, now, persist::OP_AUTO_CONFIRM_MISSIONS, |player, package| {
            player.auto_confirm_missions_response(now, &mission_type, package)
        })
}

player_operation! {
    ConfirmMissionGroup { mission_group_id: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(uid, now, persist::OP_CONFIRM_MISSION_GROUP, |player, package| {
            player.confirm_mission_group_response(now, &mission_group_id, package)
        })
}

player_operation! {
    /// 客户端抓包 R-1786877191677-0085 使用 missionIds。任务与任务组分别按各自的 ID 领取。
    ConfirmMultiGroupMissionList { mission_ids: Vec<String>, mission_group_ids: Vec<String> }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(uid, now, persist::OP_CONFIRM_MULTI_GROUP_MISSION_LIST, |player, package| {
            player.confirm_multi_group_mission_list_response(now, &mission_ids, &mission_group_ids, package)
        })
}

player_operation! {
    ExchangeMissionRewards { target_rewards_id: String }
    [SocialOnly] |worker, uid, now|
        worker.commit_current_mission_request(uid, now, persist::OP_EXCHANGE_MISSION_REWARDS, |player, package| {
            player.exchange_mission_rewards_response(now, &target_rewards_id, package)
        })
}
