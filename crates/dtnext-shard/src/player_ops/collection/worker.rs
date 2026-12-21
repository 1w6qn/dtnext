use crate::*;
use crate::persist::{
    OP_CG_COLLECTION, OP_FINISH_STORY, OP_MAINLINE_CLUE, OP_PIN_SPECIAL_OPERATOR,
    OP_RETRO_TRAIL_REWARD, OP_RETRO_UNLOCK_BLOCK,
};

impl ShardWorker {
    pub(super) fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let list = dtnext_rules::cg_collection(&mut player.player);
        player.json_delta_reply(&list, response::cg_get_collection_body)
    }

    pub(super) fn cg_add_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CG_COLLECTION, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验 CG"))?;
            let list = dtnext_rules::add_cg_collection(&mut player.player, package, cg_id)?;
            player.json_delta_reply(&list, response::cg_add_collection_body)
        })
    }

    pub(super) fn cg_remove_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CG_COLLECTION, |player, _| {
            let list = dtnext_rules::remove_cg_collection(&mut player.player, cg_id)?;
            player.json_delta_reply(&list, response::cg_remove_collection_body)
        })
    }

    pub(super) fn mainline_clue_mark(
        &mut self,
        uid: &str,
        now: i64,
        clue_id: &str,
        read: bool,
    ) -> ShardResult {
        self.commit_event_request(uid, now, OP_MAINLINE_CLUE, move |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验主线线索"))?;
            if read {
                dtnext_rules::mark_mainline_clue_read(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::mainline_clue_read_body))
            } else {
                dtnext_rules::mainline_clue::unlock_mainline_clue(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::mainline_clue_unlock_body))
            }
        })
    }

    pub(super) fn mainline_clue_rewards(&mut self, uid: &str, now: i64, ids: &[String]) -> ShardResult {
        self.commit_event_request(uid, now, OP_MAINLINE_CLUE, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法结算主线线索奖励"))?;
            let items =
                dtnext_rules::claim_mainline_clue_rewards(&mut player.player, package, now, ids)?;
            player.json_delta_reply(&items, response::mainline_clue_rewards_body)
        })
    }

    pub(super) fn unlock_special_operator_node(
        &mut self,
        uid: &str,
        now: i64,
        inst_id: &str,
        node_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_UNLOCK_SPECIAL_OPERATOR_NODE,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
                dtnext_rules::special_operator::unlock_training_node(
                    &mut player.player,
                    package,
                    now,
                    inst_id,
                    node_id,
                )?;
                Ok(player.delta_reply(response::troop_unlock_special_operator_node_body))
            },
        )
    }

    pub(super) fn pin_special_operator(&mut self, uid: &str, now: i64, inst_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_PIN_SPECIAL_OPERATOR, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let changed = dtnext_rules::special_operator::pin(&mut player.player, package, inst_id)?;
            tracing::info!(inst_id, changed, "pinSpecialOperator");
            Ok(player.delta_reply(response::troop_pin_special_operator_body))
        })
    }

    pub(crate) fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        let guide = story_id == dtnext_rules::arkodc::GUIDE_STORY_ID;
        let operation = if guide { persist::OP_ARKODC } else { OP_FINISH_STORY };
        self.commit_event_request(uid, now, operation, |player, package| {
            if guide {
                let package = package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
                dtnext_rules::arkodc::finish_guide(&mut player.player, package, now)?;
            }
            player.finish_story_response(now, story_id, package)
        })
    }

    pub(super) fn retro_pass_reward(
        &mut self,
        uid: &str,
        now: i64,
        retro_id: &str,
        activity_id: &str,
    ) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            persist::OP_RETRO_PASS_REWARD,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯补领"))?;
                let items = dtnext_rules::retro_pass_reward(
                    &mut player.player,
                    package,
                    now,
                    retro_id,
                    activity_id,
                )?;
                player.json_delta_reply(&items, response::retro_pass_reward_body)
            },
        )
    }

    pub(super) fn retro_unlock_block(&mut self, uid: &str, now: i64, retro_id: &str) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_RETRO_UNLOCK_BLOCK,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
                let outcome =
                    dtnext_rules::unlock_retro_block(&mut player.player, package, now, retro_id)?;
                tracing::info!(
                    retro_id,
                    unlocked = outcome.unlocked,
                    coin = outcome.coin,
                    "unlockRetroBlock"
                );
                let result = if outcome.unlocked { 0 } else { 1 };
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::retro_unlock_block_body(result, part.as_bytes())))
            },
        )
    }

    pub(super) fn retro_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        retro_id: &str,
        reward_id: &str,
    ) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_RETRO_TRAIL_REWARD,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
                let outcome = dtnext_rules::retro_trail_reward(
                    &mut player.player,
                    package,
                    now,
                    retro_id,
                    reward_id,
                )?;
                tracing::info!(
                    retro_id,
                    reward_id,
                    items = outcome.items.len(),
                    "getRetroTrailReward"
                );
                player.trail_reward_reply(
                    &outcome.items,
                    outcome.push_messages,
                    response::retro_trail_reward_body,
                )
            },
        )
    }
}
