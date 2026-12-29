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
        self.request(uid, now, OP_FINISH_STORY_STAGE)
            .commit_with(|receipt, player, package| {
                let (mut reply, counter) = player.finish_story_stage_response(now, stage_id, package)?;
                reply.attach_pushes(receipt.rewards(&mut player.player)?, true)?;
                if let Some(counter) = counter {
                    receipt.add_counter(dtnext_rules::activity_checkin::all_player::ACTIVITY_ID, counter, 1)?;
                }
                Ok(reply)
            })
    }
}
