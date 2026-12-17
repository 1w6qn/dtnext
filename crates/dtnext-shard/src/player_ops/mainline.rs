mod worker;

player_operation! {
    UnlockStageFog { stage_id: String }
    [Ordinary] |worker, uid, now| worker.unlock_stage_fog(uid, now, &stage_id)
}

player_operation! {
    UnlockHideStage { stage_id: String }
    [Ordinary] |worker, uid, now| worker.unlock_hide_stage(uid, now, &stage_id)
}

player_operation! {
    EditStageSixStarTag { stage_id: String, selected: Vec<String> }
    [Ordinary] |worker, uid, now| worker.edit_stage_six_star_tag(uid, now, &stage_id, &selected)
}

player_operation! {
    ConfirmSixStarReward { group_id: String, reward_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.confirm_six_star_reward(uid, now, &group_id, &reward_ids)
}

player_operation! {
    FinishStoryStage { stage_id: String }
    [Ordinary] |worker, uid, now| worker.finish_story_stage(uid, now, &stage_id)
}

player_operation! {
    GetMainlineCache {}
    [Ordinary] |worker, uid, now| worker.get_mainline_cache(uid, now)
}

player_operation! {
    GetCowLevelReward { stage_id: String }
    [Ordinary] |worker, uid, now| worker.get_cow_level_reward(uid, now, &stage_id)
}

player_operation! {
    GetMainlineRecordRewards { stage_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.get_mainline_record_rewards(uid, now, &stage_ids)
}
