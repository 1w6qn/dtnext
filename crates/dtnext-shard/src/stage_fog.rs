use dtnext_rules::act11d0::fog::{self, WARRANT_ID};


use super::{
    EMPTY_DELTA, ShardError, ShardReply, ShardResult, ShardWorker, persist, response,
};

impl ShardWorker {
    pub(super) fn unlock_stage_fog(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        if dtnext_rules::act25side::content::is_fog_stage(stage_id) {
            return self.commit_user_request_checked(
                uid,
                now,
                persist::OP_ACT25SIDE,
                |player, package| {
                    let package =
                        package.ok_or_else(|| ShardError::unavailable("关卡内容包不可用"))?;
                    dtnext_rules::act25side::content::unlock_fog(
                        &mut player.player,
                        package,
                        stage_id,
                        now,
                    )?;
                    Ok(player.delta_reply(response::quest_unlock_stage_fog_body))
                },
            );
        }
        self.commit_staged_request(
            uid,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("关卡内容包不可用"))?;
                let receipt = fog::prepare_unlock(&mut player.player, package, stage_id, now)?;
                let bytes = if let Some(receipt) = &receipt {
                    receipt.apply(&mut player.player)?;
                    let delta = player.take_delta_part();
                    response::quest_unlock_stage_fog_body(delta.as_bytes())
                } else if fog::is_fog_stage(stage_id) {
                    let delta = player.take_delta_part_with_forced(&[
                        &["inventory", WARRANT_ID],
                        &["dungeon", "stages", stage_id],
                    ]);
                    response::quest_unlock_stage_fog_body(delta.as_bytes())
                } else {
                    response::quest_unlock_stage_fog_body(EMPTY_DELTA)
                };
                Ok((receipt, bytes))
            },
            |worker, staged, (_receipt, bytes)| {
                let reply = ShardReply::plain(bytes);
                worker.append_player_result(uid, now, persist::OP_UNLOCK_STAGE_FOG, staged)?;
                Ok(reply)
            },
        )
    }
}
