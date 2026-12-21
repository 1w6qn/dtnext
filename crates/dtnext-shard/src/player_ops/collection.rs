use crate::*;
use dtnext_rules as rules;

player_operation! { |uid, now|
    MedalReward { medal_id: String, group: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_MEDAL_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验勋章"))?;
            let outcome = rules::medal::reward_medal_v2(&mut player.player, package, now, &medal_id, &group)?;
            operation_info!("player::progression", medal_id, items = outcome.items.len(), finished = outcome.finished, "rewardMedal");
            player.json_delta_reply(&outcome.items, response::medal_reward_medal_body)
        });
}

player_operation! {
    MedalSetCustomData { index: Option<String>, data: serde_json::Value }
    [Skip] |worker, uid, _now|
        worker.commit_user_request_checked(uid, 0, persist::OP_MEDAL_SET_CUSTOM, |player, _| {
            let changed = rules::medal::set_custom_data_v2(&mut player.player, index.as_deref(), &data)?;
            operation_info!("player::progression", changed, "setMedalCustomData");
            Ok(player.delta_reply(response::medal_set_custom_data_body))
        })
}

player_operation! {
    CgGetCollection {}
    [Skip] |worker, uid, _now| worker.cg_get_collection(uid)
}

player_operation! { |uid, now|
    CgAddCollection { cg_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CG_COLLECTION, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验 CG"))?;
            let list = rules::add_cg_collection(&mut player.player, package, &cg_id)?;
            player.json_delta_reply(&list, response::cg_add_collection_body)
        });
    CgRemoveCollection { cg_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CG_COLLECTION, |player, _| {
            let list = rules::remove_cg_collection(&mut player.player, &cg_id)?;
            player.json_delta_reply(&list, response::cg_remove_collection_body)
        });
    MainlineClueUnlock { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, false);
    MainlineClueRead { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, true);
    MainlineClueRewards { ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_MAINLINE_CLUE, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法结算主线线索奖励"))?;
            let items = rules::claim_mainline_clue_rewards(&mut player.player, package, now, &ids)?;
            player.json_delta_reply(&items, response::mainline_clue_rewards_body)
        });
    UnlockSpecialOperatorNode { inst_id: String, node_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_UNLOCK_SPECIAL_OPERATOR_NODE, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            rules::special_operator::unlock_training_node(
                &mut player.player, package, now, &inst_id, &node_id,
            )?;
            Ok(player.delta_reply(response::troop_unlock_special_operator_node_body))
        });
    PinSpecialOperator { inst_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_PIN_SPECIAL_OPERATOR, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let changed = rules::special_operator::pin(&mut player.player, package, &inst_id)?;
            operation_info!(worker, inst_id, changed, "pinSpecialOperator");
            Ok(player.delta_reply(response::troop_pin_special_operator_body))
        });
    TeamCollectionReward { reward_id: String } [Ordinary] =>
        commit_event_request(persist::OP_TEAM_COLLECTION_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验团队收集奖励"))?;
            let items = rules::team_collection_reward(&mut player.player, package, now, &reward_id)?;
            operation_info!("player::progression", reward_id, items = items.len(), "receiveTeamCollectionReward");
            player.json_delta_reply(&items, response::user_receive_team_collection_reward_body)
        });
    StoryReviewMarkAcceKnown {} [Ordinary] =>
        commit_user_request_checked(persist::OP_STORY_REVIEW_MARK_ACCE_KNOWN, |player, _| {
            let changed = rules::mark_story_acce_known(&mut player.player)?;
            operation_info!("player::progression", changed, "markStoryAcceKnown");
            Ok(player.delta_reply(response::storyreview_mark_acce_known_body))
        });
    StoryReviewRead { story_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_READ, |player, package| {
            let read_count = rules::read_story(&mut player.player, package, now, &story_id)?;
            operation_info!("player::progression", story_id, read_count, "readStory");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::storyreview_read_story_body(
                read_count.unwrap_or(0), part.as_bytes(),
            )))
        });
    StoryReviewUnlock { story_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_UNLOCK_BY_COIN, |player, package| {
            let unlock_ts = rules::unlock_story_by_coin(&mut player.player, package, now, &story_id)?;
            operation_info!("player::progression", story_id, unlock_ts, "unlockStoryByCoin");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::storyreview_unlock_story_by_coin_body(
                unlock_ts.unwrap_or(0), part.as_bytes(),
            )))
        });
    StoryReviewRewardGroup { group_id: String } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_REWARD_GROUP, |player, package| {
            let items = rules::reward_group(&mut player.player, package, now, &group_id)?;
            operation_info!("player::progression", group_id, items = items.len(), "rewardGroup");
            player.json_delta_reply(&items, response::storyreview_reward_group_body)
        });
    StoryReviewTrailReward { group_id: String, reward_ids: Vec<String> } [Ordinary] =>
        commit_event_request(persist::OP_STORY_REVIEW_TRAIL_REWARD, |player, package| {
            let outcome = rules::trail_reward(&mut player.player, package, now, &group_id, &reward_ids)?;
            operation_info!("player::progression", group_id, items = outcome.items.len(), "trailReward");
            player.trail_reward_reply(&outcome.items, outcome.push_messages, response::storyreview_trail_reward_body)
        });
    FinishStory { story_id: String } [Ordinary] => finish_story(&story_id);
    SpCharMissionReward { char_id: String, mission_id: String } [Ordinary] =>
        commit_event_request(persist::OP_SP_CHAR_MISSION_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取异格干员任务奖励"))?;
            let outcome = rules::get_sp_char_mission_reward(
                &mut player.player,
                package,
                now,
                &char_id,
                &mission_id,
            )?;
            operation_info!("player::progression", char_id, mission_id, items = outcome.items.len(), changed = outcome.changed, "getSpCharMissionReward");
            player.json_delta_reply(&outcome.items, response::char_build_get_sp_char_mission_reward_body)
        });
    AddonStoryUnlock { char_id: String, story_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_ADDON_STORY_UNLOCK, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法解锁密录"))?;
            let medals = rules::addon_story_unlock(&mut player.player, package, now, &char_id, &story_id)?;
            operation_info!("player::progression", char_id, story_id, medals = ?medals, "addonStoryUnlock");
            let push = if medals.is_empty() {
                b"[]".to_vec()
            } else {
                serde_json::to_vec(
                    &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": medals } }]),
                )?
            };
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::char_build_addon_story_unlock_body(
                b"null",
                &push,
                part.as_bytes(),
            )))
        });
    RetroUnlockBlock { retro_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_RETRO_UNLOCK_BLOCK, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let outcome = rules::unlock_retro_block(&mut player.player, package, now, &retro_id)?;
            operation_info!(worker,
                retro_id, unlocked = outcome.unlocked, coin = outcome.coin, "unlockRetroBlock",
            );
            let result = if outcome.unlocked { 0 } else { 1 };
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::retro_unlock_block_body(result, part.as_bytes())))
        });
    RetroTrailReward { retro_id: String, reward_id: String } [Ordinary] =>
        commit_event_request(persist::OP_RETRO_TRAIL_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let outcome = rules::retro_trail_reward(
                &mut player.player, package, now, &retro_id, &reward_id,
            )?;
            operation_info!(worker, retro_id, reward_id, items = outcome.items.len(), "getRetroTrailReward");
            player.trail_reward_reply(
                &outcome.items, outcome.push_messages, response::retro_trail_reward_body,
            )
        });
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward { retro_id: String, activity_id: String } [Ordinary] =>
        commit_event_request(persist::OP_RETRO_PASS_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯补领"))?;
            let items = rules::retro_pass_reward(
                &mut player.player, package, now, &retro_id, &activity_id,
            )?;
            player.json_delta_reply(&items, response::retro_pass_reward_body)
        });
}

impl ShardWorker {
    fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let list = rules::cg_collection(&mut player.player);
        player.json_delta_reply(&list, response::cg_get_collection_body)
    }

    fn mainline_clue_mark(
        &mut self,
        uid: &str,
        now: i64,
        clue_id: &str,
        read: bool,
    ) -> ShardResult {
        self.commit_event_request(uid, now, persist::OP_MAINLINE_CLUE, move |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验主线线索"))?;
            if read {
                rules::mark_mainline_clue_read(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::mainline_clue_read_body))
            } else {
                rules::mainline_clue::unlock_mainline_clue(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::mainline_clue_unlock_body))
            }
        })
    }

    pub(crate) fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        let guide = story_id == rules::arkodc::GUIDE_STORY_ID;
        let operation = if guide { persist::OP_ARKODC } else { persist::OP_FINISH_STORY };
        self.commit_event_request(uid, now, operation, |player, package| {
            if guide {
                let package = package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
                rules::arkodc::finish_guide(&mut player.player, package, now)?;
            }
            player.finish_story_response(now, story_id, package)
        })
    }
}
