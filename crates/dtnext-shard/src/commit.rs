//! 候选玩家状态的提交策略；各入口保留其既有 WAL 与失败语义。

use super::*;

impl ShardWorker {
    /// 低频写操作先在副本完成校验和响应编码，成功后才记录 WAL 并提交。
    pub(super) fn commit_user_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        _request: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let player = self.players.get_mut(uid).expect("player was prepared");
        let partitions = persist::changed_partitions(&mut player.player, &mut staged.player);
        if !partitions.is_empty() {
            let payload = serde_json::to_vec(
                &serde_json::json!({"operation": operation, "partitions": partitions}),
            )
            .map_err(|error| ShardError::internal(error.to_string()))?;
            self.log_record(now, uid, persist::OP_USER_COMMIT_V2, &payload);
        }
        // 响应可能消费了既有待发 delta，即使业务值未变也要提交其发送边界。
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    /// 任务域提交结果而非重算奖励：失败或无变化不落 WAL，追加成功才发布候选状态。
    pub(super) fn commit_quest_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let player = self.players.get_mut(uid).expect("prepared quest player");
        let parts = persist::changed_partitions(&mut player.player, &mut staged.player);
        if !parts.is_empty() {
            let bytes =
                serde_json::to_vec(&serde_json::json!({"questVersion": 2, "partitions": parts}))
                    .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("任务持久化不可用"))?
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        let player = self.players.get_mut(uid).expect("prepared quest player");
        player.publish_state(staged.player);
        Ok(reply)
    }

    /// 任务与勋章先完成规则和响应编码；日志追加失败时不发布候选状态。
    pub(super) fn commit_mission_medal_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        payload["missionMedalVersion"] = serde_json::json!(2);
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        if let Some(store) = self.store.as_mut() {
            store
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    pub(super) fn commit_prepared_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        self.log_record(now, uid, op, &bytes);
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    /// 寻访随机结果由准备态返回到 WAL；响应编码失败时不提交任何玩家变更。
    pub(super) fn commit_gacha_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &mut Option<serde_json::Value>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(prepared, self.package.clone());
        let mut payload = None;
        let reply = action(&mut staged, &mut payload)?;
        if let Some(mut payload) = payload {
            if payload.get("gachaVersion").is_none() {
                payload["gachaVersion"] = serde_json::json!(2);
            }
            let bytes = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store
                    .append_checked(now, uid, op, &bytes)
                    .map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    pub(super) fn commit_story_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        payload["storyReviewVersion"] = serde_json::json!(2);
        self.commit_prepared_request(uid, now, op, payload, action)
    }
}
