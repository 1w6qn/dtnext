mod worker;

player_operation! {
    MedalReward { medal_id: String, group: String }
    [Ordinary] |worker, uid, now| worker.medal_reward(uid, now, &medal_id, &group)
}

player_operation! {
    MedalSetCustomData { index: Option<String>, data: serde_json::Value }
    [Skip] |worker, uid, _now| worker.medal_set_custom_data(uid, index.as_deref(), &data)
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
    [Ordinary] |worker, uid, now| worker.team_collection_reward(uid, now, &reward_id)
}

player_operation! {
    StoryReviewMarkAcceKnown {}
    [Ordinary] |worker, uid, now| worker.story_review_mark_acce_known(uid, now)
}

player_operation! {
    StoryReviewRead { story_id: String }
    [Ordinary] |worker, uid, now| worker.story_review_read(uid, now, &story_id)
}

player_operation! {
    StoryReviewUnlock { story_id: String }
    [Ordinary] |worker, uid, now| worker.story_review_unlock(uid, now, &story_id)
}

player_operation! {
    StoryReviewRewardGroup { group_id: String }
    [Ordinary] |worker, uid, now| worker.story_review_reward_group(uid, now, &group_id)
}

player_operation! {
    StoryReviewTrailReward { group_id: String, reward_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.story_review_trail_reward(uid, now, &group_id, &reward_ids)
}

player_operation! {
    FinishStory { story_id: String }
    [Ordinary] |worker, uid, now| worker.finish_story(uid, now, &story_id)
}

player_operation! {
    SpCharMissionReward { char_id: String, mission_id: String }
    [Ordinary] |worker, uid, now| worker.sp_char_mission_reward(uid, now, &char_id, &mission_id)
}

player_operation! {
    AddonStoryUnlock { char_id: String, story_id: String }
    [Ordinary] |worker, uid, now| worker.addon_story_unlock(uid, now, &char_id, &story_id)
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
