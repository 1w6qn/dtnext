//! 规则只在候选态执行一次。回包和日志均准备成功后，分片才发布玩家状态及关联缓存。
use super::*;
use crate::activities::checkin::PreparedCounter;
use crate::partition_wal::{AuxRows, PendingState};
use dtnext_store::wal::AppendDurability;
use std::panic::Location;

/// 字段私有，发布操作必须取得同一份已提交的候选态。
#[must_use]
pub(super) struct Committed<T>(T);

impl<T> Committed<T> {
    pub(super) fn into_inner(self) -> T {
        self.0
    }
}

impl Committed<PlayerState> {
    pub(super) fn replace(
        store: &mut ShardStore,
        uid: &str,
        write: PlayerWrite,
        mut candidate: PlayerState,
        resident: bool,
    ) -> anyhow::Result<Self> {
        let snapshot = crate::partition_wal::EncodedSnapshot::from_player(&candidate)?;
        store.install_snapshot(uid, write, snapshot, resident)?;
        candidate.clear_evidence();
        Ok(Self(candidate))
    }
}

trait Candidate {
    fn state(&mut self) -> &mut PlayerState;
}

impl Candidate for PlayerState {
    fn state(&mut self) -> &mut PlayerState {
        self
    }
}

impl Candidate for PlayerWorker {
    fn state(&mut self) -> &mut PlayerState {
        &mut self.player
    }
}

// 前台结算和后台投递共享回执。后到的一方可能只读缓存并移除待投递结果。
pub(super) const MULTIPLAYER_RECEIPT: AppendDurability = AppendDurability::Sync;

#[derive(Clone, Copy)]
pub(super) enum ReplyNotices {
    None,
    Rewards,
    EventsAndRewards,
}

#[must_use]
pub(super) struct PlayerWrite {
    pub(super) now: i64,
    pub(super) operation: u16,
    pub(super) durability: AppendDurability,
    pub(super) battle: Option<Box<crate::timeline::Battle>>,
    pub(super) origin: &'static Location<'static>,
    required: Option<&'static str>,
    pub(super) rows: AuxRows,
    counter: Option<PreparedCounter>,
}

impl PlayerWrite {
    #[track_caller]
    pub(super) fn ordinary(now: i64, operation: u16) -> Self {
        Self::new(now, operation, AppendDurability::Flush)
    }

    #[track_caller]
    pub(super) fn joint(now: i64, operation: u16) -> Self {
        Self::new(now, operation, AppendDurability::Sync)
    }

    #[track_caller]
    pub(super) fn new(now: i64, operation: u16, durability: AppendDurability) -> Self {
        Self {
            now,
            operation,
            durability,
            battle: None,
            origin: Location::caller(),
            required: None,
            rows: AuxRows::new(),
            counter: None,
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

    pub(super) fn with_rows(
        mut self,
        rows: impl IntoIterator<Item = (String, Vec<u8>)>,
        required: &'static str,
    ) -> Self {
        self.durability = AppendDurability::Sync;
        self.rows
            .extend(rows.into_iter().map(|(key, value)| (key, Some(value))));
        self.require_store(required)
    }

    pub(super) fn without_row(mut self, key: String) -> Self {
        self.durability = AppendDurability::Sync;
        self.rows.insert(key, None);
        self
    }

    pub(super) fn with_counter(
        mut self,
        worker: &ShardWorker,
        activity: &str,
        counter: &str,
        increment: i64,
    ) -> ShardResult<Self> {
        self.durability = AppendDurability::Sync;
        self.counter = Some(PreparedCounter::prepare(
            worker, activity, counter, increment,
        )?);
        Ok(self)
    }

    fn commit<T: Candidate>(
        mut self,
        worker: &mut ShardWorker,
        uid: &str,
        mut candidate: T,
    ) -> ShardResult<Committed<T>> {
        let counter = self.counter.take();
        if let Some(store) = &mut worker.store {
            let current = &mut worker.players.get_mut(uid).expect("prepared player").player;
            let partitions = persist::changed_partitions(current, candidate.state())?;
            if let Some(counter) = &counter {
                let (key, value) = counter.row()?;
                self.rows.insert(key, Some(value));
            }
            store
                .submit(uid, self, PendingState::Partitions { partitions })
                .map_err(anyhow_to_shard)?;
        } else if !self.rows.is_empty() {
            return Err(ShardError::unavailable(
                self.required.unwrap_or("联合写入需要分片持久化"),
            ));
        } else if let Some(reason) = self.required {
            // 要求落盘的操作在只消费待发增量时仍可完成。
            let current = &mut worker.players.get_mut(uid).expect("prepared player").player;
            if !persist::changed_partitions(current, candidate.state())?.is_empty() {
                return Err(ShardError::unavailable(reason));
            }
        } else if !worker.memory_only {
            return Err(ShardError::unavailable("玩家持久化不可用"));
        }
        if let Some(counter) = counter {
            counter.publish(worker);
        }
        candidate.state().clear_evidence();
        Ok(Committed(candidate))
    }
}

impl ShardWorker {
    pub(super) fn commit_state(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        candidate: PlayerState,
    ) -> ShardResult<()> {
        let committed = write.commit(self, uid, candidate)?;
        self.players
            .get_mut(uid)
            .expect("prepared player")
            .publish_state(committed);
        Ok(())
    }

    pub(super) fn commit_staged_request<T, R>(
        &mut self,
        uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
        prepare: impl FnOnce(&Self, &mut PlayerState, T) -> ShardResult<(R, PlayerWrite)>,
    ) -> ShardResult<R> {
        let mut staged = self
            .player_mut(uid)
            .map_err(anyhow_to_shard)?
            .fork_request();
        let result = action(&mut staged, self.resources.package.as_deref())?;
        let (reply, write) = prepare(self, &mut staged.player, result)?;
        let mut committed = write.commit(self, uid, staged)?;
        let player = self.players.get_mut(uid).expect("player was prepared");
        if !player
            .player
            .shares_partition(&committed.0.player, "status")
        {
            let name = dtnext_rules::social_profile::nickname(&mut committed.0.player);
            if name != dtnext_rules::social_profile::nickname(&mut player.player) {
                self.social_directory.observe_name(self.shard_id, uid, name);
            }
        }
        player.publish_request(committed);
        Ok(reply)
    }

    pub(super) fn commit_with_receipt<T, R>(
        &mut self,
        uid: &str,
        write: PlayerWrite,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
        receipt: impl FnOnce(&Self, &mut PlayerState, T) -> ShardResult<R>,
    ) -> ShardResult<R> {
        self.commit_staged_request(uid, action, |worker, staged, result| {
            Ok((receipt(worker, staged, result)?, write))
        })
    }

    #[track_caller]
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
    #[track_caller]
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
        let write = PlayerWrite::ordinary(now, operation).require_store(missing_store);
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
    #[track_caller]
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

    #[track_caller]
    pub(super) fn commit_reward_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reply(
            uid,
            now,
            operation,
            ReplyNotices::Rewards,
            |player, package| Ok((action(player, package)?, None)),
        )
    }

    #[track_caller]
    pub(super) fn commit_user_request_checked<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        self.commit_user_partitions(uid, now, operation, AppendDurability::Flush, action)
    }
    #[track_caller]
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
    #[track_caller]
    pub(super) fn commit_event_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reply(
            uid,
            now,
            operation,
            ReplyNotices::EventsAndRewards,
            |player, package| Ok((action(player, package)?, None)),
        )
    }

    #[track_caller]
    pub(super) fn commit_reply(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        notices: ReplyNotices,
        action: impl FnOnce(
            &mut PlayerWorker,
            Option<&Package>,
        ) -> ShardResult<(ShardReply, Option<Box<crate::timeline::Battle>>)>,
    ) -> ShardResult {
        let mut write = PlayerWrite::ordinary(now, operation);
        self.commit_staged_request(
            uid,
            |player, package| match notices {
                ReplyNotices::EventsAndRewards => {
                    Self::with_request_notices(action)(player, package)
                }
                _ => Ok((action(player, package)?, Vec::new())),
            },
            |worker, staged, ((mut reply, battle), events)| {
                if !matches!(notices, ReplyNotices::None) {
                    reply.attach_push_batches(
                        events,
                        worker.reward_notices(uid, staged, now)?,
                        true,
                    )?;
                }
                write.battle = battle;
                Ok((reply, write))
            },
        )
    }

    pub(super) fn with_request_notices<T>(
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<(T, Vec<serde_json::Value>)>
    {
        move |player, package| {
            let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
            let reply = action(player, package)?;
            Ok((reply, notices.take(&mut player.player)?))
        }
    }
}
