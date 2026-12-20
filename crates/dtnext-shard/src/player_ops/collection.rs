mod worker;

use crate::persist;

player_operation! {
    MedalReward { medal_id: String, group: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_MEDAL_REWARD, |player, package| {
            player.medal_reward_response(now, &medal_id, &group, package)
        })
}

player_operation! {
    MedalSetCustomData { index: Option<String>, data: serde_json::Value }
    [Skip] |worker, uid, _now|
        worker.commit_user_request_checked(uid, 0, persist::OP_MEDAL_SET_CUSTOM, |player, _| {
            player.medal_set_custom_data_response(index.as_deref(), &data)
        })
}

player_operation! {
    CgGetCollection {}
    [Skip] |worker, uid, _now| worker.cg_get_collection(uid)
}

player_operation! {
    CgAddCollection { cg_id: String }
    [Ordinary] |worker, uid, now| worker.cg_add_collection(uid, now, &cg_id)
}

player_operation! {
    CgRemoveCollection { cg_id: String }
    [Ordinary] |worker, uid, now| worker.cg_remove_collection(uid, now, &cg_id)
}

player_operation! {
    MainlineClueUnlock { clue_id: String }
    [Ordinary] |worker, uid, now| worker.mainline_clue_mark(uid, now, &clue_id, false)
}

player_operation! {
    MainlineClueRead { clue_id: String }
    [Ordinary] |worker, uid, now| worker.mainline_clue_mark(uid, now, &clue_id, true)
}

player_operation! {
    MainlineClueRewards { ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.mainline_clue_rewards(uid, now, &ids)
}

player_operation! {
    UnlockSpecialOperatorNode { inst_id: String, node_id: String }
    [Ordinary] |worker, uid, now| worker.unlock_special_operator_node(uid, now, &inst_id, &node_id)
}

player_operation! {
    PinSpecialOperator { inst_id: String }
    [Ordinary] |worker, uid, now| worker.pin_special_operator(uid, now, &inst_id)
}

player_operation! {
    TeamCollectionReward { reward_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_TEAM_COLLECTION_REWARD, |player, package| {
            player.team_collection_reward_response(now, &reward_id, package)
        })
}

player_operation! {
    StoryReviewMarkAcceKnown {}
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_STORY_REVIEW_MARK_ACCE_KNOWN, |player, _| {
            player.story_review_mark_acce_known_response()
        })
}

player_operation! {
    StoryReviewRead { story_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_STORY_REVIEW_READ, |player, package| {
            player.story_review_read_response(now, &story_id, package)
        })
}

player_operation! {
    StoryReviewUnlock { story_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_STORY_REVIEW_UNLOCK_BY_COIN, |player, package| {
            player.story_review_unlock_response(now, &story_id, package)
        })
}

player_operation! {
    StoryReviewRewardGroup { group_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_STORY_REVIEW_REWARD_GROUP, |player, package| {
            player.story_review_reward_group_response(now, &group_id, package)
        })
}

player_operation! {
    StoryReviewTrailReward { group_id: String, reward_ids: Vec<String> }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_STORY_REVIEW_TRAIL_REWARD, |player, package| {
            player.story_review_trail_reward_response(now, &group_id, &reward_ids, package)
        })
}

player_operation! {
    FinishStory { story_id: String }
    [Ordinary] |worker, uid, now| worker.finish_story(uid, now, &story_id)
}

player_operation! {
    SpCharMissionReward { char_id: String, mission_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_SP_CHAR_MISSION_REWARD, |player, package| {
            player.sp_char_mission_reward_response(now, &char_id, &mission_id, package)
        })
}

player_operation! {
    AddonStoryUnlock { char_id: String, story_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_ADDON_STORY_UNLOCK, |player, package| {
            player.addon_story_unlock_response(now, &char_id, &story_id, package)
        })
}

player_operation! {
    RetroUnlockBlock { retro_id: String }
    [Ordinary] |worker, uid, now| worker.retro_unlock_block(uid, now, &retro_id)
}

player_operation! {
    RetroTrailReward { retro_id: String, reward_id: String }
    [Ordinary] |worker, uid, now| worker.retro_trail_reward(uid, now, &retro_id, &reward_id)
}

player_operation! {
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward { retro_id: String, activity_id: String }
    [Ordinary] |worker, uid, now| worker.retro_pass_reward(uid, now, &retro_id, &activity_id)
}
