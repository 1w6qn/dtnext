//! 候选玩家状态的提交策略；各入口保留其既有 WAL 与失败语义。

use super::*;

impl ShardWorker {
    fn commit_staged_request<T>(
        &mut self,
        uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<T, ShardError>,
        before_publish: impl FnOnce(&mut Self, &mut PlayerState, T) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(prepared, self.resources.package.clone());
        let result = action(&mut staged, self.resources.package.as_deref())?;
        let reply = before_publish(self, &mut staged.player, result)?;
        // 响应可能消费了既有待发 delta，即使业务值未变也要提交其发送边界。
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    fn append_optional_checked_json(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: &serde_json::Value,
    ) -> Result<(), ShardError> {
        let bytes =
            serde_json::to_vec(payload).map_err(|error| ShardError::internal(error.to_string()))?;
        if let Some(store) = self.store.as_mut() {
            store
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        Ok(())
    }

    /// 低频写操作先在副本完成校验和响应编码，成功后才记录 WAL 并提交。
    pub(super) fn commit_user_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_partitions(uid, now, operation, false, action)
    }

    pub(super) fn commit_user_request_checked(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_partitions(uid, now, operation, true, action)
    }

    fn commit_user_partitions(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        checked: bool,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let player = worker.players.get_mut(uid).expect("player was prepared");
            let partitions = persist::changed_partitions(&mut player.player, staged);
            if !partitions.is_empty() {
                let payload = serde_json::json!({"operation": operation, "partitions": partitions});
                if checked {
                    worker.append_optional_checked_json(uid, now, persist::OP_USER_COMMIT_V2, &payload)?;
                } else {
                    let bytes = serde_json::to_vec(&payload)
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                    worker.log_record(now, uid, persist::OP_USER_COMMIT_V2, &bytes);
                }
            }
            Ok(reply)
        })
    }

    /// 任务域提交结果而非重算奖励：失败或无变化不落 WAL，追加成功才发布候选状态。
    pub(super) fn commit_quest_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let player = worker.players.get_mut(uid).expect("prepared quest player");
            let parts = persist::changed_partitions(&mut player.player, staged);
            if !parts.is_empty() {
                let bytes = serde_json::to_vec(
                    &serde_json::json!({"questVersion": 2, "partitions": parts}),
                )
                .map_err(|error| ShardError::internal(error.to_string()))?;
                worker
                    .store
                    .as_mut()
                    .ok_or_else(|| ShardError::unavailable("任务持久化不可用"))?
                    .append_checked(now, uid, op, &bytes)
                    .map_err(anyhow_to_shard)?;
            }
            Ok(reply)
        })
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
        self.commit_staged_request(uid, action, |worker, _, reply| {
            payload["missionMedalVersion"] = serde_json::json!(2);
            worker.append_optional_checked_json(uid, now, op, &payload)?;
            Ok(reply)
        })
    }

    pub(super) fn commit_prepared_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, _, reply| {
            let bytes = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            worker.log_record(now, uid, op, &bytes);
            Ok(reply)
        })
    }

    pub(super) fn commit_recycle_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
                let version = staged.player.version();
                let reply = action(staged, package)?;
                Ok((reply, staged.player.version() != version))
            },
            |worker, _, (reply, changed)| {
                if changed {
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
    }

    pub(super) fn commit_timed_building_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker) -> ShardResult,
    ) -> ShardResult {
        payload["version"] = serde_json::json!(3);
        self.commit_staged_request(uid, |staged, _| {
            let version = staged.player.version();
            let reply = action(staged)?;
            Ok((reply, staged.player.version() != version))
        }, |worker, _, (reply, changed)| {
            if changed {
                worker.append_optional_checked_json(uid, now, op, &payload)?;
            }
            Ok(reply)
        })
    }

    /// 寻访随机结果由准备态返回到 WAL；响应编码失败时不提交任何玩家变更。
    pub(super) fn commit_gacha_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &mut Option<serde_json::Value>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |staged, _| {
                let mut payload = None;
                let reply = action(staged, &mut payload)?;
                Ok((reply, payload))
            },
            |worker, _, (reply, payload)| {
                if let Some(mut payload) = payload {
                    if payload.get("gachaVersion").is_none() {
                        payload["gachaVersion"] = serde_json::json!(2);
                    }
                    worker.append_optional_checked_json(uid, now, op, &payload)?;
                }
                Ok(reply)
            },
        )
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
