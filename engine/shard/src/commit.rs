//! 规则在候选态执行。回包和日志均准备成功后，分片才发布玩家状态及关联缓存。
use super::*;
use crate::activities::checkin::PreparedCounter;
use crate::storage::partitions::{AuxRows, EncodedSnapshot, PendingState};
use dtnext_rules::system_push::RequestNotices;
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

pub(super) enum Snapshot {
    Template(EncodedSnapshot),
    Replace(PlayerState),
}

#[must_use]
pub(super) struct PlayerWrite {
    pub(super) now: i64,
    pub(super) operation: u16,
    pub(super) durability: AppendDurability,
    pub(super) trace: Option<Box<crate::timeline::Trace>>,
    pub(super) origin: &'static Location<'static>,
    required: Option<&'static str>,
    pub(super) rows: AuxRows,
    counter: Option<PreparedCounter>,
}

impl PlayerWrite {
    #[track_caller]
    pub(super) fn ordinary(now: i64, operation: u16) -> Self {
        Self {
            now,
            operation,
            durability: AppendDurability::Flush,
            trace: None,
            origin: Location::caller(),
            required: None,
            rows: AuxRows::new(),
            counter: None,
        }
    }

    pub(super) fn with_trace(mut self, trace: Box<crate::timeline::Trace>) -> Self {
        self.trace = Some(trace);
        self
    }

    pub(super) fn bind<'a>(self, worker: &'a mut ShardWorker, uid: &'a str) -> PlayerRequest<'a> {
        PlayerRequest { worker, uid, write: self }
    }

    fn add_rows(&mut self, rows: impl IntoIterator<Item = (String, Vec<u8>)>, required: &'static str) {
        self.durability = AppendDurability::Sync;
        self.required = Some(required);
        self.rows.extend(rows.into_iter().map(|(key, value)| (key, Some(value))));
    }

    pub(super) fn add_counter(
        &mut self,
        worker: &ShardWorker,
        activity: &str,
        counter: &str,
        increment: i64,
    ) -> ShardResult<()> {
        self.durability = AppendDurability::Sync;
        self.counter = Some(PreparedCounter::prepare(worker, activity, counter, increment)?);
        Ok(())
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
            store.submit(uid, self, PendingState::Partitions { partitions }).map_err(anyhow_to_shard)?;
        } else if !self.rows.is_empty() {
            return Err(ShardError::unavailable(self.required.unwrap_or("联合写入需要分片持久化")));
        } else if let Some(reason) = self.required {
            // 要求落盘的操作在只消费待发增量时仍可完成。
            let current = &mut worker.players.get_mut(uid).expect("prepared player").player;
            if !persist::changed_partitions(current, candidate.state())?.is_empty() {
                return Err(ShardError::unavailable(reason));
            }
        } else if !worker.memory_only {
            return Err(ShardError::unavailable("玩家持久化不可用"));
        } else if worker.players[uid].player.version() != candidate.state().version() || counter.is_some() {
            worker.memory_write_seq = worker.memory_write_seq.wrapping_add(1);
        }
        if let Some(counter) = counter {
            counter.publish(worker);
        }
        let current = &mut worker.players.get_mut(uid).expect("prepared player").player;
        let next = candidate.state();
        if !current.shares_partition(next, "status") {
            let name = dtnext_rules::social_profile::nickname(next);
            if name != dtnext_rules::social_profile::nickname(current) {
                worker.social_directory.observe_name(worker.shard_id, uid, name);
            }
        }
        next.clear_evidence();
        Ok(Committed(candidate))
    }
}

#[must_use]
pub(super) struct PlayerRequest<'a> {
    worker: &'a mut ShardWorker,
    uid: &'a str,
    write: PlayerWrite,
}

// 回执只能读取已发布状态，并将额外变更加入当前写入。
pub(super) struct Receipt<'a> {
    worker: &'a ShardWorker,
    uid: &'a str,
    write: &'a mut PlayerWrite,
}

impl Receipt<'_> {
    pub(super) fn resources(&self) -> &crate::resources::ShardResources {
        &self.worker.resources
    }

    pub(super) fn previous(&self) -> &PlayerState {
        &self.worker.players.get(self.uid).expect("prepared player").player
    }

    pub(super) fn rewards(&self, staged: &mut PlayerState) -> ShardResult<Vec<serde_json::Value>> {
        self.worker.reward_notices(self.uid, staged, self.write.now)
    }

    pub(super) fn add_counter(&mut self, activity: &str, counter: &str, increment: i64) -> ShardResult<()> {
        self.write.add_counter(self.worker, activity, counter, increment)
    }

    pub(super) fn add_rows(
        &mut self,
        rows: impl IntoIterator<Item = (String, Vec<u8>)>,
        required: &'static str,
    ) {
        self.write.add_rows(rows, required);
    }
}

impl ShardWorker {
    pub(super) fn next_write_seq(&self) -> u64 {
        self.store.as_ref().map_or_else(|| self.memory_write_seq.wrapping_add(1), ShardStore::next_seq)
    }

    #[track_caller]
    pub(super) fn request<'a>(&'a mut self, uid: &'a str, now: i64, operation: u16) -> PlayerRequest<'a> {
        PlayerWrite::ordinary(now, operation).bind(self, uid)
    }

    pub(super) fn reward_notices(
        &self,
        uid: &str,
        staged: &mut PlayerState,
        now: i64,
    ) -> ShardResult<Vec<serde_json::Value>> {
        let previous = &self.players.get(uid).expect("prepared player").player;
        Ok(dtnext_rules::push_refresh::reward_notices(
            previous,
            staged,
            self.resources.package.as_deref(),
            Some(self.resources.shop.as_ref()),
            now,
        )?)
    }
}

impl PlayerRequest<'_> {
    pub(super) fn now(&self) -> i64 {
        self.write.now
    }

    pub(super) fn resources(&self) -> &crate::resources::ShardResources {
        &self.worker.resources
    }

    pub(super) fn durability(mut self, durability: AppendDurability) -> Self {
        self.write.durability = durability;
        self
    }

    /// 仅消费待发 delta 时无需日志。
    pub(super) fn require_store(mut self, message: &'static str) -> Self {
        self.write.required = Some(message);
        self
    }

    pub(super) fn with_rows(
        mut self,
        rows: impl IntoIterator<Item = (String, Vec<u8>)>,
        required: &'static str,
    ) -> Self {
        self.write.add_rows(rows, required);
        self
    }

    pub(super) fn without_row(mut self, key: String) -> Self {
        self.write.rows.insert(key, None);
        self
    }

    pub(super) fn commit_aux(self) -> ShardResult<()> {
        let store = self.worker.store.as_mut().ok_or_else(|| {
            ShardError::unavailable(self.write.required.unwrap_or("联合写入需要分片持久化"))
        })?;
        store.submit(self.uid, self.write, PendingState::Auxiliary).map(drop).map_err(anyhow_to_shard)
    }

    pub(super) fn commit_state(self, candidate: PlayerState) -> ShardResult<()> {
        let Self { worker, uid, write } = self;
        let committed = write.commit(worker, uid, candidate)?;
        worker.players.get_mut(uid).expect("prepared player").publish_state(committed);
        Ok(())
    }

    pub(super) fn commit_snapshot(self, snapshot: Snapshot) -> anyhow::Result<()> {
        let Self { worker, uid, mut write } = self;
        let (mut candidate, encoded, initialize) = match snapshot {
            Snapshot::Template(encoded) => {
                let state = encoded.player()?;
                worker.reserve_player_room()?;
                (state, encoded, true)
            }
            Snapshot::Replace(mut state) => {
                if let Some(current) = worker.players.get(uid) {
                    state.prepare_replacement_delta(&current.player)?;
                }
                let encoded = EncodedSnapshot::from_player(&state)?;
                (state, encoded, false)
            }
        };
        let store = worker.store.as_mut().ok_or_else(|| anyhow::anyhow!("存档快照需要分片持久化"))?;
        write.durability = AppendDurability::Sync;
        store.install_snapshot(uid, write, encoded, initialize || worker.players.contains_key(uid))?;
        if initialize {
            worker.insert_resident(uid, candidate);
        } else {
            let name = dtnext_rules::social_profile::nickname(&mut candidate);
            worker.social_directory.observe_name(worker.shard_id, uid, name);
            if let Some(player) = worker.players.get_mut(uid) {
                candidate.clear_evidence();
                player.publish_state(Committed(candidate));
                player.clear_derived_caches();
            }
        }
        Ok(())
    }

    pub(super) fn commit_with<T>(
        self,
        action: impl FnOnce(&mut Receipt<'_>, &mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        let Self { worker, uid, mut write } = self;
        let mut staged = worker.player_mut(uid).map_err(anyhow_to_shard)?.fork_request();
        let result = action(
            &mut Receipt { worker, uid, write: &mut write },
            &mut staged,
            worker.resources.package.as_deref(),
        )?;
        let committed = write.commit(worker, uid, staged)?;
        worker.players.get_mut(uid).expect("prepared player").publish_request(committed);
        Ok(result)
    }

    pub(super) fn commit_action<T>(
        self,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult<T>,
    ) -> ShardResult<T> {
        self.commit_with(|_, player, package| action(player, package))
    }

    pub(super) fn commit_refresh<T>(
        self,
        rule: &'static str,
        source: Option<T>,
        apply: impl FnOnce(&mut PlayerWorker, T) -> ShardResult<()>,
    ) -> ShardResult<()> {
        let Some(source) = source else { return Ok(()) };
        self.commit_action(|player, _| {
            player.player.record_rule(rule);
            apply(player, source)
        })
    }

    pub(super) fn commit_object(
        self,
        invalid_body: &'static str,
        forced: &[&[&str]],
        apply: impl FnOnce(&mut PlayerState, Option<&Package>) -> ShardResult<serde_json::Value>,
    ) -> ShardResult {
        self.commit_with(|receipt, player, package| {
            let state = &mut player.player;
            let version = state.version();
            let notices = RequestNotices::capture(state);
            let mut body = apply(state, package)?;
            if state.version() != version {
                let mut messages = notices.take(state)?;
                messages.extend(receipt.rewards(state)?);
                crate::activities::push::merge(&mut body, messages)?;
            }
            ShardReply::json_with_delta(&body, state, forced, invalid_body)
        })
    }

    pub(super) fn commit_package<R: Into<ShardReply>>(
        self,
        missing_package: &'static str,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult<R>,
    ) -> ShardResult {
        self.commit_events(|player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable(missing_package))?;
            action(player, package).map(Into::into)
        })
    }

    pub(super) fn commit_events(
        self,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_events_with(|_, player, package| action(player, package))
    }

    pub(super) fn commit_events_with(
        self,
        action: impl FnOnce(&mut Receipt<'_>, &mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reply(ReplyNotices::EventsAndRewards, |receipt, player, package| {
            Ok((action(receipt, player, package)?, None))
        })
    }

    /// 当前响应只取本次新增的通知，后台积压仍由账号同步投递。
    pub(super) fn commit_reply(
        self,
        notices: ReplyNotices,
        action: impl FnOnce(
            &mut Receipt<'_>,
            &mut PlayerWorker,
            Option<&Package>,
        ) -> ShardResult<(ShardReply, Option<Box<crate::timeline::Trace>>)>,
    ) -> ShardResult {
        self.commit_with(|receipt, player, package| {
            let pending = matches!(notices, ReplyNotices::EventsAndRewards)
                .then(|| RequestNotices::capture(&mut player.player));
            let (mut reply, trace) = action(receipt, player, package)?;
            if !matches!(notices, ReplyNotices::None) {
                let events = match pending {
                    Some(pending) => pending.take(&mut player.player)?,
                    None => Vec::new(),
                };
                reply.attach_push_batches(events, receipt.rewards(&mut player.player)?, true)?;
            }
            receipt.write.trace = trace;
            Ok(reply)
        })
    }
}
