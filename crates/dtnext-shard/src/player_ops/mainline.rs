mod worker;

use crate::persist;

player_operation! { |uid, now|
    UnlockStageFog { stage_id: String } [Ordinary] => unlock_stage_fog(&stage_id);
    UnlockHideStage { stage_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_UNLOCK_HIDE_STAGE, |player, package|
            player.unlock_hide_stage_response(&stage_id, package, now));
    EditStageSixStarTag { stage_id: String, selected: Vec<String> } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_SIX_STAR_TAG, |player, package|
            player.edit_stage_six_star_tag_response(&stage_id, &selected, package));
    ConfirmSixStarReward { group_id: String, reward_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_CONFIRM_SIX_STAR_REWARD, |player, package|
            player.confirm_six_star_reward_response(now, &group_id, &reward_ids, package));
    FinishStoryStage { stage_id: String } [Ordinary] => finish_story_stage(&stage_id);
    GetMainlineCache {} [Ordinary] =>
        commit_event_request(persist::OP_GET_MAINLINE_CACHE, |player, package|
            player.get_mainline_cache_response(now, package));
    GetCowLevelReward { stage_id: String } [Ordinary] =>
        commit_event_request(persist::OP_GET_COW_LEVEL_REWARD, |player, package|
            player.get_cow_level_reward_response(now, &stage_id, package));
    GetMainlineRecordRewards { stage_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_GET_MAINLINE_RECORD_REWARDS, |player, package|
            player.get_mainline_record_rewards_response(now, &stage_ids, package));
}
