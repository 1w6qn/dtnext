use crate::*;
use crate::persist::{
    OP_CONFIRM_SIX_STAR_REWARD, OP_EDIT_SIX_STAR_TAG, OP_FINISH_STORY_STAGE,
    OP_GET_COW_LEVEL_REWARD, OP_GET_MAINLINE_CACHE, OP_GET_MAINLINE_RECORD_REWARDS,
    OP_UNLOCK_HIDE_STAGE,
};

impl ShardWorker {
    pub(crate) fn unlock_hide_stage(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_UNLOCK_HIDE_STAGE, |player, package| {
            player.unlock_hide_stage_response(stage_id, package, now)
        })
    }

    pub(crate) fn edit_stage_six_star_tag(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        selected: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EDIT_SIX_STAR_TAG, |player, package| {
            player.edit_stage_six_star_tag_response(stage_id, selected, package)
        })
    }

    pub(crate) fn confirm_six_star_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_event_request(uid, now, OP_CONFIRM_SIX_STAR_REWARD, |player, package| {
            player.confirm_six_star_reward_response(now, group_id, reward_ids, package)
        })
    }

    /// /quest/finishStoryStage。参与全服签到计数的首通和分片统计一起提交。
    pub(crate) fn finish_story_stage(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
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
                    )?;
                } else {
                    worker.append_player_result(uid, now, OP_FINISH_STORY_STAGE, staged)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn get_mainline_cache(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_GET_MAINLINE_CACHE, |player, package| {
            player.get_mainline_cache_response(now, package)
        })
    }

    pub(super) fn get_cow_level_reward(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_event_request(uid, now, OP_GET_COW_LEVEL_REWARD, |player, package| {
            player.get_cow_level_reward_response(now, stage_id, package)
        })
    }

    pub(super) fn get_mainline_record_rewards(
        &mut self,
        uid: &str,
        now: i64,
        stage_ids: &[String],
    ) -> ShardResult {
        self.commit_event_request(
            uid,
            now,
            OP_GET_MAINLINE_RECORD_REWARDS,
            |player, package| player.get_mainline_record_rewards_response(now, stage_ids, package),
        )
    }
}
