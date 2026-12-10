//! 普通关卡命令与战斗结果的持久化提交；记录格式保持不变。

use super::*;

impl ShardWorker {
    /// 任务域提交结果而非重算奖励：失败或无变化不落 WAL，追加成功才发布候选状态。
    pub(in crate) fn commit_quest_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            worker.append_quest_state(uid, now, op, staged)?;
            Ok(reply)
        })
    }

    pub(in crate) fn commit_checkin_story_stage(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |player, package| player.finish_story_stage_response(now, stage_id, package),
            |worker, staged, (reply, counter)| {
                if let Some(counter) = counter {
                    worker.commit_checkin_counter(
                        uid,
                        staged,
                        dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                        counter,
                        1,
                    )?;
                } else {
                    worker.append_quest_state(uid, now, OP_FINISH_STORY_STAGE, staged)?;
                }
                Ok(reply)
            },
        )
    }

    fn append_quest_state(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        staged: &mut PlayerState,
    ) -> Result<(), ShardError> {
        let player = self.players.get_mut(uid).expect("prepared quest player");
        let parts = persist::changed_partitions(&mut player.player, staged);
        if !parts.is_empty() {
            let bytes = serde_json::to_vec(
                &serde_json::json!({"questVersion": 2, "partitions": parts}),
            )
            .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("任务持久化不可用"))?
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        Ok(())
    }

    pub(super) fn append_activity_battle(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        prepared: &mut dtnext_state::PlayerState,
    ) -> Result<(), ShardError> {
        let current = &mut self
            .players
            .get_mut(uid)
            .expect("prepared battle player")
            .player;
        let partitions = persist::changed_partitions(current, prepared);
        let payload = serde_json::to_vec(&serde_json::json!({
            "operation": operation,
            "partitions": partitions,
        }))
        .map_err(|error| ShardError::internal(error.to_string()))?;
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
            .append_checked(now, uid, persist::OP_USER_COMMIT_V2, &payload)
            .map_err(anyhow_to_shard)?;
        Ok(())
    }
}
