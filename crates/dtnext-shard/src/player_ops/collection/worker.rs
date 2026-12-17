use crate::*;
use crate::persist::{
    OP_ADDON_STORY_UNLOCK, OP_CG_COLLECTION, OP_FINISH_STORY, OP_MAINLINE_CLUE,
    OP_PIN_SPECIAL_OPERATOR, OP_RETRO_TRAIL_REWARD, OP_RETRO_UNLOCK_BLOCK,
    OP_SP_CHAR_MISSION_REWARD, OP_STORY_REVIEW_MARK_ACCE_KNOWN, OP_STORY_REVIEW_READ,
    OP_STORY_REVIEW_REWARD_GROUP, OP_STORY_REVIEW_TRAIL_REWARD, OP_STORY_REVIEW_UNLOCK_BY_COIN,
    OP_TEAM_COLLECTION_REWARD,
};

impl ShardWorker {
    pub(super) fn medal_reward(&mut self, uid: &str, now: i64, medal_id: &str, group: &str) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::MedalRecord::Reward as u16,
            |player, package| player.medal_reward_response(now, medal_id, group, package),
        )
    }

    pub(super) fn medal_set_custom_data(
        &mut self,
        uid: &str,
        index: Option<&str>,
        data: &serde_json::Value,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            0,
            persist::MedalRecord::Layout as u16,
            |player, _| player.medal_set_custom_data_response(index, data),
        )
    }

    pub(super) fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let list = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::cg_collection(&mut player.player)
        };
        let cg_list =
            serde_json::to_vec(&list)?;
        let part = self.take_player_delta_part(uid);
        Ok(ShardReply::plain(response::cg_get_collection_body(&cg_list, part.as_bytes())))
    }

    pub(super) fn cg_add_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CG_COLLECTION, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验 CG"))?;
            let list = dtnext_rules::add_cg_collection(&mut player.player, package, cg_id)
                .map_err(ShardError::from)?;
            let cg_list =
                serde_json::to_vec(&list)?;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::cg_add_collection_body(&cg_list, part.as_bytes())))
        })
    }

    pub(super) fn cg_remove_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CG_COLLECTION, |player, _package| {
            let list = dtnext_rules::remove_cg_collection(&mut player.player, cg_id)
                .map_err(ShardError::from)?;
            let cg_list =
                serde_json::to_vec(&list)?;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::cg_remove_collection_body(
                &cg_list,
                part.as_bytes(),
            )))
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
                dtnext_rules::mark_mainline_clue_read(&mut player.player, package, clue_id)
            } else {
                dtnext_rules::mainline_clue::unlock_mainline_clue(&mut player.player, package, clue_id)
            }
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            let body = if read {
                response::mainline_clue_read_body(part.as_bytes())
            } else {
                response::mainline_clue_unlock_body(part.as_bytes())
            };
            Ok(ShardReply::plain(body))
        })
    }

    pub(super) fn mainline_clue_rewards(&mut self, uid: &str, now: i64, ids: &[String]) -> ShardResult {
        self.commit_event_request(uid, now, OP_MAINLINE_CLUE, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法结算主线线索奖励"))?;
            let items =
                dtnext_rules::claim_mainline_clue_rewards(&mut player.player, package, now, ids)
                    .map_err(ShardError::from)?;
            let items = PlayerWorker::granted_items_json(&items)?;
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::mainline_clue_rewards_body(
                &items,
                part.as_bytes(),
            )))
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
                )
                .map_err(ShardError::from)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::troop_unlock_special_operator_node_body(
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn pin_special_operator(&mut self, uid: &str, now: i64, inst_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_PIN_SPECIAL_OPERATOR, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let changed = dtnext_rules::special_operator::pin(&mut player.player, package, inst_id)
                .map_err(ShardError::from)?;
            tracing::info!(inst_id, changed, "pinSpecialOperator");
            Ok(player.delta_reply(response::troop_pin_special_operator_body))
        })
    }

    pub(crate) fn team_collection_reward(&mut self, uid: &str, now: i64, reward_id: &str) -> ShardResult {
        self.commit_event_request(uid, now, OP_TEAM_COLLECTION_REWARD, |player, package| {
            player.team_collection_reward_response(now, reward_id, package)
        })
    }

    pub(super) fn story_review_mark_acce_known(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_STORY_REVIEW_MARK_ACCE_KNOWN,
            |player, _| player.story_review_mark_acce_known_response(),
        )
    }

    pub(super) fn story_review_read(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_STORY_REVIEW_READ,
            |player, package| player.story_review_read_response(now, story_id, package),
        )
    }

    pub(super) fn story_review_unlock(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_STORY_REVIEW_UNLOCK_BY_COIN,
            |player, package| player.story_review_unlock_response(now, story_id, package),
        )
    }

    pub(super) fn story_review_reward_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_STORY_REVIEW_REWARD_GROUP,
            |player, package| player.story_review_reward_group_response(now, group_id, package),
        )
    }

    pub(super) fn story_review_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_STORY_REVIEW_TRAIL_REWARD,
            |player, package| {
                player.story_review_trail_reward_response(now, group_id, reward_ids, package)
            },
        )
    }

    pub(crate) fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        if story_id == dtnext_rules::arkodc::GUIDE_STORY_ID {
            return self.commit_event_request(
                uid,
                now,
                persist::OP_ARKODC,
                |player, package| {
                    let package =
                        package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
                    dtnext_rules::arkodc::finish_guide(&mut player.player, package, now)?;
                    player.finish_story_response(now, story_id, Some(package))
                },
            );
        }
        self.commit_event_request(
            uid,
            now,
            OP_FINISH_STORY,
            |player, package| player.finish_story_response(now, story_id, package),
        )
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
                )
                .map_err(ShardError::from)?;
                let items = PlayerWorker::granted_items_json(&items)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::retro_pass_reward_body(&items, part.as_bytes())))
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
                    dtnext_rules::unlock_retro_block(&mut player.player, package, now, retro_id)
                        .map_err(ShardError::from)?;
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
                let items = serde_json::to_vec(&outcome.items)?;
                let push = activities::push::append_encoded(None, outcome.push_messages)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::retro_trail_reward_body(
                    &items,
                    push.as_deref(),
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn sp_char_mission_reward(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        mission_id: &str,
    ) -> ShardResult {
        self.commit_event_request(uid, now, OP_SP_CHAR_MISSION_REWARD, |p, package| p.sp_char_mission_reward_response(now, char_id, mission_id, package))
    }

    pub(crate) fn addon_story_unlock(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        story_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_ADDON_STORY_UNLOCK, |p, package| p.addon_story_unlock_response(now, char_id, story_id, package))
    }
}
