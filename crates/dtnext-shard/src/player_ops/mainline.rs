mod worker;

use crate::{persist, ShardError};
use dtnext_contract::response;
use dtnext_rules as rules;

player_operation! { |uid, now|
    UnlockStageFog { stage_id: String } [Ordinary] => unlock_stage_fog(&stage_id);
    UnlockHideStage { stage_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_UNLOCK_HIDE_STAGE, |player, package| {
            let changed = rules::unlock_hide_stage(&mut player.player, package, now, &stage_id)?;
            operation_info!("player::progression", stage_id, changed, "unlockHideStage");
            Ok(player.delta_reply(response::quest_unlock_hide_stage_body))
        });
    EditStageSixStarTag { stage_id: String, selected: Vec<String> } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_SIX_STAR_TAG, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验六星关卡"))?;
            rules::edit_stage_six_star_tag(&mut player.player, package, &stage_id, &selected)?;
            operation_info!("player::progression", stage_id, runes = selected.len(), "editStageSixStarTag");
            Ok(player.delta_reply(response::quest_edit_stage_six_star_tag_body))
        });
    ConfirmSixStarReward { group_id: String, reward_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_CONFIRM_SIX_STAR_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理六星里程碑"))?;
            let items = rules::confirm_six_star_reward(
                &mut player.player,
                package,
                now,
                &group_id,
                &reward_ids,
            )?;
            operation_info!("player::progression", group_id, rewards = items.len(), "confirmSixStarReward");
            player.json_delta_reply(&items, response::quest_confirm_six_star_reward_body)
        });
    FinishStoryStage { stage_id: String } [Ordinary] => finish_story_stage(&stage_id);
    GetMainlineCache {} [Ordinary] =>
        commit_event_request(persist::OP_GET_MAINLINE_CACHE, |player, package| {
            let items = rules::mainline_cache(&mut player.player, package, now)?;
            operation_info!("player::progression", items = items.len(), "getMainlineCache");
            player.json_delta_reply(&items, response::quest_get_mainline_cache_body)
        });
    GetCowLevelReward { stage_id: String } [Ordinary] =>
        commit_event_request(persist::OP_GET_COW_LEVEL_REWARD, |player, package| {
            let rewards = rules::cow_level_reward(&mut player.player, package, now, &stage_id)?;
            operation_info!("player::progression", stage_id, rewards = rewards.len(), "getCowLevelReward");
            player.json_delta_reply(&rewards, response::quest_get_cow_level_reward_body)
        });
    GetMainlineRecordRewards { stage_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_GET_MAINLINE_RECORD_REWARDS, |player, package| {
            let outcome = rules::mainline_record_rewards(&mut player.player, package, now, &stage_ids)?;
            operation_info!("player::progression", items = outcome.items.len(), "getMainlineRecordRewards");
            player.json_delta_reply(&outcome.reward_items, response::quest_get_mainline_record_rewards_body)
        });
}
