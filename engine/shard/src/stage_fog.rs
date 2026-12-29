use super::{EMPTY_DELTA, ShardError, ShardReply, ShardResult, ShardWorker, persist, response};
use dtnext_rules::{act11d0::fog::{self, WARRANT_ID}, act25side::content};

impl ShardWorker {
    pub(super) fn unlock_stage_fog(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        let side = content::is_fog_stage(stage_id);
        let operation = if side { persist::OP_ACT25SIDE } else { persist::OP_UNLOCK_STAGE_FOG };
        self.request(uid, now, operation).commit_action(|player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("关卡内容包不可用"))?;
            if side {
                content::unlock_fog(&mut player.player, package, stage_id, now)?;
            } else if let Some(receipt) = fog::prepare_unlock(&mut player.player, package, stage_id, now)? {
                receipt.apply(&mut player.player)?;
            } else if fog::is_fog_stage(stage_id) {
                let delta = player.take_delta_part_with_forced(&[
                    &["inventory", WARRANT_ID],
                    &["dungeon", "stages", stage_id],
                ]);
                return Ok(ShardReply::plain(response::progression_quest_unlock_stage_fog_body(delta.as_bytes())));
            } else {
                return Ok(ShardReply::plain(response::progression_quest_unlock_stage_fog_body(EMPTY_DELTA)));
            }
            Ok(player.delta_reply(response::progression_quest_unlock_stage_fog_body))
        })
    }
}
