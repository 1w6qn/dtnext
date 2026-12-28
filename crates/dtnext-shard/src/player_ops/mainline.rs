mod worker {
    use crate::persist::OP_FINISH_STORY_STAGE;
    use crate::*;

    impl ShardWorker {
        /// /quest/finishStoryStage。参与全服签到计数的首通和分片统计一起提交。
        pub(crate) fn finish_story_stage(
            &mut self,
            uid: &str,
            now: i64,
            stage_id: &str,
        ) -> ShardResult {
            self.commit_staged_request(
                uid,
                |player, package| player.finish_story_stage_response(now, stage_id, package),
                |worker, staged, (mut reply, counter)| {
                    worker.attach_reward_notices(uid, staged, now, &mut reply)?;
                    if let Some(counter) = counter {
                        worker.commit_checkin_counter(
                            uid,
                            staged,
                            dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                            counter,
                            1,
                            crate::commit::PlayerWrite::joint(now, crate::persist::OP_PLAYER_AUX),
                        )?;
                    } else {
                        worker.append_player_result(uid, now, OP_FINISH_STORY_STAGE, staged)?;
                    }
                    Ok(reply)
                },
            )
        }
    }
}

use dtnext_rules as rules;

player_rules! { |now, player|
    UnlockHideStage(req: HiddenStageUnlockRequest) [user OP_UNLOCK_HIDE_STAGE]
        |package| changed = rules::unlock_hide_stage(package, now, &req.stage_id)
        log("player::progression", stage_id = req.stage_id, changed, "unlockHideStage") => quest_unlock_hide_stage_body;
    EditStageSixStarTag(req: EditStageSixStarTagRequest) [user OP_EDIT_SIX_STAR_TAG]
        |package: "内容包未加载，无法校验六星关卡"| _ = rules::edit_stage_six_star_tag(package, &req.stage_id, &req.selected)
        log("player::progression", stage_id = req.stage_id, runes = req.selected.len(), "editStageSixStarTag")
        => quest_edit_stage_six_star_tag_body;
    ConfirmSixStarReward(req: ConfirmSixStarRewardRequest) [event OP_CONFIRM_SIX_STAR_REWARD]
        |package: "内容包未加载，无法处理六星里程碑"| items = rules::confirm_six_star_reward(
            package, now, &req.group_id, &req.reward_ids,
        )
        log("player::progression", group_id = req.group_id, rewards = items.len(), "confirmSixStarReward")
        => quest_confirm_six_star_reward_body[items];
    GetMainlineCache(_req: GetMainlineCacheRequest) [event OP_GET_MAINLINE_CACHE]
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
