use dtnext_rules::act11d0::fog::{self, UnlockReceipt, WARRANT_ID};
use dtnext_state::PlayerState;

use super::{
    EMPTY_DELTA, ShardError, ShardResult, ShardWorker, anyhow_to_shard, persist, response,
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
                    let delta = player.take_delta_part();
                    Self::tower_bytes(response::quest_unlock_stage_fog_body(delta.as_bytes()))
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
            |worker, _, (receipt, bytes)| {
                if let (Some(store), Some(receipt)) = (worker.store.as_mut(), receipt) {
                    let payload = serde_json::to_vec(&receipt)
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                    store
                        .append_checked(now, uid, persist::OP_UNLOCK_STAGE_FOG, &payload)
                        .map_err(anyhow_to_shard)?;
                }
                Self::tower_bytes(bytes)
            },
        )
    }
}

pub(super) fn replay(state: &mut PlayerState, payload: &[u8]) -> anyhow::Result<()> {
    let receipt: UnlockReceipt = dtnext_json::from_slice(payload)?;
    let mut staged = state.fork();
    receipt.apply(&mut staged)?;
    *state = staged;
    Ok(())
}
