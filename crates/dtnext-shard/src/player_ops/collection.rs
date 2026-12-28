use crate::*;
use dtnext_rules as rules;

player_rules! { |now, player|
    MedalReward(req: GetRewardMedalRequest) [commit_action OP_MEDAL_REWARD]
        |package: "内容包未加载，无法校验勋章"| outcome = rules::medal::reward_medal_v2(package, now, &req.medal_id, &req.group)
        log("player::progression", medal_id = req.medal_id, items = outcome.items.len(),
            finished = outcome.finished, "rewardMedal")
        => progression_medal_reward_medal_body[outcome.items];
    CgAddCollection(req: CGGalleryAddFavouriteRequest) [commit_action OP_CG_COLLECTION]
        |package: "内容包未加载，无法校验 CG"| list = rules::add_cg_collection(package, &req.cg_id)
        => progression_cg_add_collection_body[list];
    CgRemoveCollection(req: CGGalleryRemoveFavouriteRequest) [commit_action OP_CG_COLLECTION]
        |_| list = rules::remove_cg_collection(&req.cg_id) => progression_cg_remove_collection_body[list];
    MainlineClueRewards(req: Anniv7thGetRewardsRequest) [commit_events OP_MAINLINE_CLUE]
        |package: "内容包未加载，无法结算主线线索奖励"| items = rules::claim_mainline_clue_rewards(package, now, &req.ids)
        => progression_mainline_clue_rewards_body[items];
    UnlockSpecialOperatorNode(req: SpecialOperatorBoardUnlockNodeRequest) [commit_action OP_UNLOCK_SPECIAL_OPERATOR_NODE]
        |package: "内容包未加载"| _ = rules::special_operator::unlock_training_node(package, now, &req.inst_id, &req.node_id)
        => operators_troop_unlock_special_operator_node_body;
    PinSpecialOperator(req: ChangePinnedSpecialOperatorRequest) [commit_action OP_PIN_SPECIAL_OPERATOR]
        |package: "内容包未加载"| changed = rules::special_operator::pin(package, &req.inst_id)
        log(worker, inst_id = req.inst_id, changed, "pinSpecialOperator") => operators_troop_pin_special_operator_body;
    TeamCollectionReward(req: ReceiveTeamCollectionRewardRequest) [commit_events OP_TEAM_COLLECTION_REWARD]
        |package: "内容包未加载，无法校验团队收集奖励"| items = rules::team_collection_reward(package, now, &req.reward_id)
        log("player::progression", reward_id = req.reward_id, items = items.len(), "receiveTeamCollectionReward")
        => profile_user_receive_team_collection_reward_body[items];
    StoryReviewMarkAcceKnown(_req: MarkStoryAcceKnownRequest) [commit_action OP_STORY_REVIEW_MARK_ACCE_KNOWN]
        |_| changed = rules::mark_story_acce_known()
        log("player::progression", changed, "markStoryAcceKnown") => progression_storyreview_mark_acce_known_body;
    StoryReviewRead(req: ReadStoryRequest) [commit_events OP_STORY_REVIEW_READ]
        |package| read_count = rules::read_story(package, now, &req.story_id)
        log("player::progression", story_id = req.story_id, read_count, "readStory")
        => progression_storyreview_read_story_body(read_count.unwrap_or(0));
    StoryReviewUnlock(req: UnlockReviewByCoinRequest) [commit_events OP_STORY_REVIEW_UNLOCK_BY_COIN]
        |package| unlock_ts = rules::unlock_story_by_coin(package, now, &req.story_id)
        log("player::progression", story_id = req.story_id, unlock_ts, "unlockStoryByCoin")
        => progression_storyreview_unlock_story_by_coin_body(unlock_ts.unwrap_or(0));
    StoryReviewRewardGroup(req: StoryReviewRewardRequest) [commit_events OP_STORY_REVIEW_REWARD_GROUP]
        |package| items = rules::reward_group(package, now, &req.group_id)
        log("player::progression", group_id = req.group_id, items = items.len(), "rewardGroup")
        => progression_storyreview_reward_group_body[items];
    SpCharMissionReward(req: GetSpCharMissionRewardRequest) [commit_events OP_SP_CHAR_MISSION_REWARD]
        |package: "内容包未加载，无法领取异格干员任务奖励"| outcome = rules::get_sp_char_mission_reward(
            package, now, &req.char_id, &req.mission_id,
        )
        log("player::progression", char_id = req.char_id, mission_id = req.mission_id,
            items = outcome.items.len(), changed = outcome.changed, "getSpCharMissionReward")
        => operators_char_build_get_sp_char_mission_reward_body[outcome.items];
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward(req: RetroGetPassRewardRequest) [commit_events OP_RETRO_PASS_REWARD]
        |package: "内容包未加载，无法处理回溯补领"| items = rules::retro_pass_reward(package, now, &req.retro_id, &req.activity_id)
        => progression_retro_pass_reward_body[items];
}

player_operation! {
    MedalSetCustomData { index: Option<String>, data: serde_json::Value }
    [Skip] |worker, uid, _now|
        worker.request(uid, 0, persist::OP_MEDAL_SET_CUSTOM).commit_action(|player, _| {
            let changed = rules::medal::set_custom_data_v2(&mut player.player, index.as_deref(), &data)?;
            operation_info!("player::progression", changed, "setMedalCustomData");
            Ok(player.delta_reply(response::progression_medal_set_custom_data_body))
        })
}

player_operation! {
    CgGetCollection {}
    [Skip] |worker, uid, _now| worker.cg_get_collection(uid)
}

player_operation! { |uid, now|
    MainlineClueUnlock { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, false);
    MainlineClueRead { clue_id: String } [Ordinary] => mainline_clue_mark(&clue_id, true);
    StoryReviewTrailReward { group_id: String, reward_ids: Vec<String> } [Ordinary] =>
        request(persist::OP_STORY_REVIEW_TRAIL_REWARD).commit_events(|player, package| {
            let outcome = rules::trail_reward(&mut player.player, package, now, &group_id, &reward_ids)?;
            operation_info!("player::progression", group_id, items = outcome.items.len(), "trailReward");
            player.trail_reward_reply(&outcome.items, outcome.push_messages, response::progression_storyreview_trail_reward_body)
        });
    FinishStory { story_id: String } [Ordinary] => finish_story(&story_id);
    AddonStoryUnlock { char_id: String, story_id: String } [Ordinary] =>
        request(persist::OP_ADDON_STORY_UNLOCK).commit_action(|player, package| {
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
            Ok(player.delta_reply(|delta| response::operators_char_build_addon_story_unlock_body(&push, delta)))
        });
    RetroUnlockBlock { retro_id: String } [Ordinary] =>
        request(persist::OP_RETRO_UNLOCK_BLOCK).commit_action(|player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let outcome = rules::unlock_retro_block(&mut player.player, package, now, &retro_id)?;
            operation_info!(worker,
                retro_id, unlocked = outcome.unlocked, coin = outcome.coin, "unlockRetroBlock",
            );
            let result = if outcome.unlocked { 0 } else { 1 };
            Ok(player.delta_reply(|delta| response::progression_retro_unlock_block_body(result, delta)))
        });
    RetroTrailReward { retro_id: String, reward_id: String } [Ordinary] =>
        request(persist::OP_RETRO_TRAIL_REWARD).commit_events(|player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let outcome = rules::retro_trail_reward(
                &mut player.player, package, now, &retro_id, &reward_id,
            )?;
            operation_info!(worker, retro_id, reward_id, items = outcome.items.len(), "getRetroTrailReward");
            player.trail_reward_reply(
                &outcome.items, outcome.push_messages, response::progression_retro_trail_reward_body,
            )
        });
}

impl ShardWorker {
    fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let list = rules::cg_collection(&mut player.player);
        player.json_delta_reply(&list, response::progression_cg_get_collection_body)
    }

    fn mainline_clue_mark(
        &mut self,
        uid: &str,
        now: i64,
        clue_id: &str,
        read: bool,
    ) -> ShardResult {
        self.request(uid, now, persist::OP_MAINLINE_CLUE).commit_events(move |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验主线线索"))?;
            if read {
                rules::mark_mainline_clue_read(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::progression_mainline_clue_read_body))
            } else {
                rules::mainline_clue::unlock_mainline_clue(&mut player.player, package, clue_id)?;
                Ok(player.delta_reply(response::progression_mainline_clue_unlock_body))
            }
        })
    }

    pub(crate) fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        let guide = story_id == rules::arkodc::GUIDE_STORY_ID;
        let operation = if guide { persist::OP_ARKODC } else { persist::OP_FINISH_STORY };
        self.request(uid, now, operation).commit_events(|player, package| {
            if guide {
                let package = package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
                rules::arkodc::finish_guide(&mut player.player, package, now)?;
            }
            player.finish_story_response(now, story_id, package)
        })
    }
}
