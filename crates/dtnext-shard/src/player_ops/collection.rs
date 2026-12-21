mod worker;

use crate::persist;

player_operation! { |uid, now|
    MedalReward { medal_id: String, group: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_MEDAL_REWARD, |player, package|
            player.medal_reward_response(now, &medal_id, &group, package));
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

player_operation! { |uid, now|
    CgAddCollection { cg_id: String } [Ordinary] => cg_add_collection(&cg_id);
    CgRemoveCollection { cg_id: String } [Ordinary] => cg_remove_collection(&cg_id);
    MainlineClueUnlock { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, false);
    MainlineClueRead { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, true);
    MainlineClueRewards { ids: Vec<String> } [Ordinary] => mainline_clue_rewards(&ids);
    UnlockSpecialOperatorNode { inst_id: String, node_id: String } [Ordinary] =>
        unlock_special_operator_node(&inst_id, &node_id);
    PinSpecialOperator { inst_id: String } [Ordinary] => pin_special_operator(&inst_id);
    TeamCollectionReward { reward_id: String } [Ordinary] =>
        commit_event_request(persist::OP_TEAM_COLLECTION_REWARD, |player, package|
            player.team_collection_reward_response(now, &reward_id, package));
    StoryReviewMarkAcceKnown {} [Ordinary] =>
        commit_user_request_checked(persist::OP_STORY_REVIEW_MARK_ACCE_KNOWN, |player, _|
            player.story_review_mark_acce_known_response());
    StoryReviewRead { story_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_READ, |player, package|
            player.story_review_read_response(now, &story_id, package));
    StoryReviewUnlock { story_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_UNLOCK_BY_COIN, |player, package|
            player.story_review_unlock_response(now, &story_id, package));
    StoryReviewRewardGroup { group_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_REWARD_GROUP, |player, package|
            player.story_review_reward_group_response(now, &group_id, package));
    StoryReviewTrailReward { group_id: String, reward_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_TRAIL_REWARD, |player, package|
            player.story_review_trail_reward_response(now, &group_id, &reward_ids, package));
    FinishStory { story_id: String } [Ordinary] => finish_story(&story_id);
    SpCharMissionReward { char_id: String, mission_id: String } [Ordinary] =>
        commit_event_request(persist::OP_SP_CHAR_MISSION_REWARD, |player, package|
            player.sp_char_mission_reward_response(now, &char_id, &mission_id, package));
    AddonStoryUnlock { char_id: String, story_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_ADDON_STORY_UNLOCK, |player, package|
            player.addon_story_unlock_response(now, &char_id, &story_id, package));
    RetroUnlockBlock { retro_id: String } [Ordinary] => retro_unlock_block(&retro_id);
    RetroTrailReward { retro_id: String, reward_id: String } [Ordinary] =>
        retro_trail_reward(&retro_id, &reward_id);
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward { retro_id: String, activity_id: String } [Ordinary] =>
        retro_pass_reward(&retro_id, &activity_id);
}
