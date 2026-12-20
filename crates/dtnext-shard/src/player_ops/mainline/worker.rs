use crate::*;
use crate::persist::OP_FINISH_STORY_STAGE;

impl ShardWorker {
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
}
