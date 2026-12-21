mod worker;

use dtnext_rules as rules;

player_rules! { |now, player|
    UnlockHideStage { stage_id: String } [user OP_UNLOCK_HIDE_STAGE]
        |package| changed = rules::unlock_hide_stage(package, now, &stage_id)
        log("player::progression", stage_id, changed, "unlockHideStage") => quest_unlock_hide_stage_body;
    EditStageSixStarTag { stage_id: String, selected: Vec<String> } [user OP_EDIT_SIX_STAR_TAG]
        |package: "内容包未加载，无法校验六星关卡"| _ = rules::edit_stage_six_star_tag(package, &stage_id, &selected)
        log("player::progression", stage_id, runes = selected.len(), "editStageSixStarTag")
        => quest_edit_stage_six_star_tag_body;
    ConfirmSixStarReward { group_id: String, reward_ids: Vec<String> } [event OP_CONFIRM_SIX_STAR_REWARD]
        |package: "内容包未加载，无法处理六星里程碑"| items = rules::confirm_six_star_reward(package, now, &group_id, &reward_ids)
        log("player::progression", group_id, rewards = items.len(), "confirmSixStarReward")
        => quest_confirm_six_star_reward_body[items];
    GetMainlineCache {} [event OP_GET_MAINLINE_CACHE]
        |package| items = rules::mainline_cache(package, now)
        log("player::progression", items = items.len(), "getMainlineCache") => quest_get_mainline_cache_body[items];
    GetCowLevelReward { stage_id: String } [event OP_GET_COW_LEVEL_REWARD]
        |package| rewards = rules::cow_level_reward(package, now, &stage_id)
        log("player::progression", stage_id, rewards = rewards.len(), "getCowLevelReward")
        => quest_get_cow_level_reward_body[rewards];
    GetMainlineRecordRewards { stage_ids: Vec<String> } [event OP_GET_MAINLINE_RECORD_REWARDS]
        |package| outcome = rules::mainline_record_rewards(package, now, &stage_ids)
        log("player::progression", items = outcome.items.len(), "getMainlineRecordRewards")
        => quest_get_mainline_record_rewards_body[outcome.reward_items];
}

player_operation! { |uid, now|
    UnlockStageFog { stage_id: String } [Ordinary] => unlock_stage_fog(&stage_id);
    FinishStoryStage { stage_id: String } [Ordinary] => finish_story_stage(&stage_id);
}
