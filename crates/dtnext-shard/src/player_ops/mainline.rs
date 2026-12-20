mod worker;

use crate::persist;

player_operation! {
    UnlockStageFog { stage_id: String }
    [Ordinary] |worker, uid, now| worker.unlock_stage_fog(uid, now, &stage_id)
}

player_operation! {
    UnlockHideStage { stage_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UNLOCK_HIDE_STAGE, |player, package| {
            player.unlock_hide_stage_response(&stage_id, package, now)
        })
}

player_operation! {
    EditStageSixStarTag { stage_id: String, selected: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_EDIT_SIX_STAR_TAG, |player, package| {
            player.edit_stage_six_star_tag_response(&stage_id, &selected, package)
        })
}

player_operation! {
    ConfirmSixStarReward { group_id: String, reward_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_CONFIRM_SIX_STAR_REWARD, |player, package| {
            player.confirm_six_star_reward_response(now, &group_id, &reward_ids, package)
        })
}

player_operation! {
    FinishStoryStage { stage_id: String }
    [Ordinary] |worker, uid, now| worker.finish_story_stage(uid, now, &stage_id)
}

player_operation! {
    GetMainlineCache {}
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_GET_MAINLINE_CACHE, |player, package| {
            player.get_mainline_cache_response(now, package)
        })
}

player_operation! {
    GetCowLevelReward { stage_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_GET_COW_LEVEL_REWARD, |player, package| {
            player.get_cow_level_reward_response(now, &stage_id, package)
        })
}

player_operation! {
    GetMainlineRecordRewards { stage_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_GET_MAINLINE_RECORD_REWARDS, |player, package| {
            player.get_mainline_record_rewards_response(now, &stage_ids, package)
        })
}
