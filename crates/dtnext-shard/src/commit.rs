//! 规则只在候选态执行一次。回包和日志均准备成功后，分片才发布玩家状态及关联缓存。
use super::*;
use dtnext_store::wal::AppendDurability;

// 前台结算和后台投递共享回执。后到的一方可能只读缓存并移除待投递结果。
pub(super) const MULTIPLAYER_RECEIPT: AppendDurability = AppendDurability::Sync;

#[derive(Clone, Copy)]
pub(super) enum ReplyNotices {
    None,
    Rewards,
    EventsAndRewards,
}

pub(super) struct PlayerWrite {
    pub(super) now: i64,
    pub(super) operation: u16,
    pub(super) durability: AppendDurability,
    pub(super) battle: Option<Box<crate::timeline::Battle>>,
    required: Option<&'static str>,
}

impl PlayerWrite {
    pub(super) fn joint(now: i64, operation: u16) -> Self {
        Self::new(now, operation, AppendDurability::Sync)
    }

    pub(super) fn new(now: i64, operation: u16, durability: AppendDurability) -> Self {
        Self {
            now,
            operation,
            durability,
            battle: None,
            required: None,
        }
    }

    fn require_store(mut self, message: &'static str) -> Self {
        self.required = Some(message);
        self
    }

    pub(super) fn with_battle(mut self, battle: Box<crate::timeline::Battle>) -> Self {
        self.battle = Some(battle);
        self
    }

    pub(super) fn append(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        staged: &mut PlayerState,
    ) -> ShardResult<()> {
        if self.required.is_none() && worker.store.is_none() {
            return if worker.memory_only {
                Ok(())
            } else {
                Err(ShardError::unavailable("玩家持久化不可用"))
            };
        }
        let current = &mut worker.players.get_mut(uid).expect("prepared player").player;
        let partitions = persist::changed_partitions(current, staged)?;
        // 仅消费待发增量仍须发布候选态。要求持久化的命令也只为实际变更写日志。
        if partitions.is_empty() {
            return Ok(());
        }
        let store = worker
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable(self.required.unwrap_or("玩家持久化不可用")))?;
        store
            .append_partitions(uid, self, partitions)
            .map_err(anyhow_to_shard)
    }
}

impl ShardWorker {
    pub(super) fn commit_staged_request<T, R>(
        &mut self,
        uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<T, ShardError>,
        before_publish: impl FnOnce(&mut Self, &mut PlayerState, T) -> ShardResult<R>,
    ) -> ShardResult<R> {
        let mut staged = self
            .player_mut(uid)
            .map_err(anyhow_to_shard)?
            .fork_request();
        let result = action(&mut staged, self.resources.package.as_deref())?;
        let reply = before_publish(self, &mut staged.player, result)?;
        let player = self.players.get_mut(uid).expect("player was prepared");
        if !player.player.shares_partition(&staged.player, "status") {
            let name = dtnext_rules::social_profile::nickname(&mut staged.player);
            if name != dtnext_rules::social_profile::nickname(&mut player.player) {
                self.social_directory.observe_name(self.shard_id, uid, name);
            }
        }
        player.publish_request(staged);
        Ok(reply)
    }

    pub(super) fn append_player_result(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        staged: &mut PlayerState,
    ) -> Result<(), ShardError> {
        PlayerWrite::new(now, operation, AppendDurability::Flush).append(self, uid, staged)
    }

    pub(super) fn commit_with_receipt<T, R>(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
        receipt: impl FnOnce(&Self, &mut PlayerState, T) -> ShardResult<R>,
    ) -> ShardResult<R> {
        self.commit_staged_request(uid, action, |worker, staged, result| {
            let reply = receipt(worker, staged, result)?;
            write.append(worker, uid, staged)?;
            Ok(reply)
        })
    }

    pub(super) fn commit_required_request<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        durability: AppendDurability,
        missing_store: &'static str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        let write = PlayerWrite::new(now, operation, durability).require_store(missing_store);
        self.commit_with_receipt(uid, write, action, |_, _, result| Ok(result))
    }

    /// 此类写入即使在内存模式也要求非空变更先落日志。无变更时仍发布 delta 的消费。
    pub(super) fn commit_logged_object(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        missing_store: &'static str,
        invalid_body: &'static str,
        forced: &[&[&str]],
        apply: impl FnOnce(&mut PlayerState, Option<&Package>) -> ShardResult<serde_json::Value>,
    ) -> ShardResult {
        let write =
            PlayerWrite::new(now, operation, AppendDurability::Flush).require_store(missing_store);
        self.commit_with_receipt(
            uid,
            write,
            |player, package| {
                let notices =
                    dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
                let body = apply(&mut player.player, package)?;
                Ok((body, notices.take(&mut player.player)?))
            },
            |worker, staged, (mut body, mut messages)| {
                messages.extend(worker.reward_notices(uid, staged, now)?);
                crate::activities::push::merge(&mut body, messages)?;
                ShardReply::json_with_delta(&body, staged, forced, invalid_body)
            },
        )
    }

    // 前台活动命令只追加事件，由提交层统一取回；后台刷新留给账号同步。
    pub(super) fn commit_package_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        missing_package: &'static str,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult<Vec<u8>>,
    ) -> ShardResult {
        self.commit_event_request(uid, now, operation, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable(missing_package))?;
            action(player, package).map(ShardReply::plain)
        })
    }

    pub(super) fn reward_notices(
        &self,
        uid: &str,
        staged: &mut PlayerState,
        now: i64,
    ) -> Result<Vec<serde_json::Value>, ShardError> {
        let previous = &self.players.get(uid).expect("prepared player").player;
        Ok(dtnext_rules::push_refresh::reward_notices(
            previous,
            staged,
            self.resources.package.as_deref(),
            Some(self.resources.shop.as_ref()),
            now,
        )?)
    }

    pub(super) fn attach_reward_notices(
        &self,
        uid: &str,
        staged: &mut PlayerState,
        now: i64,
        reply: &mut ShardReply,
    ) -> Result<(), ShardError> {
        reply.attach_pushes(self.reward_notices(uid, staged, now)?, true)
    }

    pub(super) fn commit_reward_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reply(uid, now, operation, ReplyNotices::Rewards, |player, package| {
            Ok((action(player, package)?, None))
        })
    }

    pub(super) fn commit_user_request_checked<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        self.commit_user_partitions(uid, now, operation, AppendDurability::Flush, action)
    }
    pub(super) fn commit_user_partitions<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        durability: AppendDurability,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        let write = PlayerWrite::new(now, operation, durability);
        self.commit_with_receipt(uid, write, action, |_, _, result| Ok(result))
    }

    /// 规则只追加消息，当前响应取走新增部分，后台积压仍由账号同步投递。
    pub(super) fn commit_event_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reply(uid, now, operation, ReplyNotices::EventsAndRewards, |player, package| {
            Ok((action(player, package)?, None))
        })
    }

    pub(super) fn commit_reply(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        notices: ReplyNotices,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>)
            -> ShardResult<(ShardReply, Option<Box<crate::timeline::Battle>>)>,
    ) -> ShardResult {
        self.commit_staged_request(
            uid,
            |player, package| match notices {
                ReplyNotices::EventsAndRewards => Self::with_request_notices(action)(player, package),
                _ => Ok((action(player, package)?, Vec::new())),
            },
            |worker, staged, ((mut reply, battle), events)| {
                if !matches!(notices, ReplyNotices::None) {
                    reply.attach_push_batches(events, worker.reward_notices(uid, staged, now)?, true)?;
                }
                let mut write = PlayerWrite::new(now, operation, AppendDurability::Flush);
                write.battle = battle;
                write.append(worker, uid, staged)?;
                Ok(reply)
            },
        )
    }

    pub(super) fn with_request_notices<T>(
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> impl FnOnce(
        &mut PlayerWorker,
        Option<&Package>,
    ) -> ShardResult<(T, Vec<serde_json::Value>)> {
        move |player, package| {
            let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
            let reply = action(player, package)?;
            Ok((reply, notices.take(&mut player.player)?))
        }
    }
}
