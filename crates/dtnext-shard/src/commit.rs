//! Applied player-state commits. Business rules run once on a private candidate;
//! only the resulting partitions are persisted, before candidate publication.
use super::*;
use dtnext_store::wal::AppendDurability;
use crate::resources::ShardResources;

fn initialize_current_building_skill_scope(player: &mut PlayerState, resources: &ShardResources, now: i64) -> Result<(), ShardError> {
    if resources.package.is_none() { return Ok(()); }
    building::tick_elapsed(player, building::BuildingTickResources {
        formulas: &resources.manufact_formulas, constants: &resources.building_constants,
        trading: &resources.trading, clue: &resources.clue, package: resources.package.as_deref(),
    }, now, dtnext_rules::building_timeline::CURRENT_VERSION).map(|_| ()).map_err(anyhow_to_shard)
}

enum WalPolicy {
    AllowMemory,
    Required(&'static str),
}

impl ShardWorker {
    pub(super) fn commit_staged_request<T, R>(
        &mut self, uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<T, ShardError>,
        before_publish: impl FnOnce(&mut Self, &mut PlayerState, T) -> ShardResult<R>,
    ) -> ShardResult<R> {
        let mut staged = self.player_mut(uid).map_err(anyhow_to_shard)?.fork_request();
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

    pub(super) fn append_player_result(&mut self, uid: &str, now: i64, operation: u16, staged: &mut PlayerState) -> Result<(), ShardError> {
        self.append_player_result_durable(uid, now, operation, staged, AppendDurability::Flush)
    }

    pub(super) fn append_player_result_durable(&mut self, uid: &str, now: i64, operation: u16, staged: &mut PlayerState, durability: AppendDurability) -> Result<(), ShardError> {
        self.append_partitions(uid, now, operation, staged, durability, WalPolicy::AllowMemory)
    }

    fn append_partitions(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        staged: &mut PlayerState,
        durability: AppendDurability,
        policy: WalPolicy,
    ) -> ShardResult<()> {
        if matches!(policy, WalPolicy::AllowMemory) && self.store.is_none() {
            return if self.memory_only {
                Ok(())
            } else {
                Err(ShardError::unavailable("玩家持久化不可用"))
            };
        }
        let current = &mut self.players.get_mut(uid).expect("player was prepared").player;
        let partitions = persist::changed_partitions(current, staged)?;
        // 仅消费待发增量时仍须发布候选态，但没有要写入的分区。
        if partitions.is_empty() {
            return Ok(());
        }
        let store = self.store.as_mut().ok_or_else(|| ShardError::unavailable(match policy {
            WalPolicy::Required(message) => message,
            WalPolicy::AllowMemory => "玩家持久化不可用",
        }))?;
        store.append_with_durability(now, uid, operation, partitions, durability)
            .map_err(anyhow_to_shard)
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
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            worker.append_partitions(
                uid, now, operation, staged, durability, WalPolicy::Required(missing_store),
            )?;
            Ok(reply)
        })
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
        self.commit_staged_request(
            uid,
            |player, package| {
                let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
                let body = apply(&mut player.player, package)?;
                Ok((body, notices.take(&mut player.player)?))
            },
            |worker, staged, (mut body, mut messages)| {
                messages.extend(worker.reward_notices(uid, staged, now)?);
                crate::activities::push::merge(&mut body, messages)?;
                let fields = staged.take_delta_fields(forced);
                let delta = dtnext_json::from_str(&format!("{{{fields}}}"))?;
                body.as_object_mut()
                    .ok_or_else(|| ShardError::internal(invalid_body))?
                    .insert("playerDataDelta".to_owned(), delta);
                let reply = ShardReply::json(&body)?;
                worker.append_partitions(
                    uid, now, operation, staged, AppendDurability::Flush, WalPolicy::Required(missing_store),
                )?;
                Ok(reply)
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
        &self, uid: &str, staged: &mut PlayerState, now: i64,
    ) -> Result<Vec<serde_json::Value>, ShardError> {
        let previous = &self.players.get(uid).expect("prepared player").player;
        Ok(dtnext_rules::push_refresh::reward_notices(
            previous, staged, self.resources.package.as_deref(), self.resources.shop.as_deref(), now,
        )?)
    }

    pub(super) fn attach_reward_notices(
        &self, uid: &str, staged: &mut PlayerState, now: i64, reply: &mut ShardReply,
    ) -> Result<(), ShardError> {
        let messages = self.reward_notices(uid, staged, now)?;
        if !messages.is_empty() {
            reply.bytes = crate::response_push::attach(&reply.bytes, messages, true)?.into();
        }
        Ok(())
    }

    pub(super) fn commit_reward_request(
        &mut self, uid: &str, now: i64, operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, mut reply| {
            worker.attach_reward_notices(uid, staged, now, &mut reply)?;
            worker.append_player_result(uid, now, operation, staged)?;
            Ok(reply)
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
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            worker.append_player_result_durable(uid, now, operation, staged, durability)?;
            Ok(reply)
        })
    }
    pub(super) fn commit_activity_vote_request(&mut self, uid: &str, now: i64, activity_id: &str, taste_choice: i64, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        let (counter, field) = match taste_choice { 1 => ("sweet", "sweetVote"), 2 => ("salty", "saltyVote"), _ => return self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, action) };
        self.commit_staged_request(uid, Self::with_request_notices(action), |worker, staged, mut reply| {
            worker.attach_reward_notices(uid, staged, now, &mut reply)?;
            let current = &mut worker.players.get_mut(uid).expect("prepared vote player").player;
            let read = |state: &mut PlayerState| state.get(&["activity", "CHECKIN_VS", activity_id]).and_then(|v| v.get(field).and_then(serde_json::Value::as_i64)).unwrap_or(0);
            let increment = read(staged).saturating_sub(read(current));
            if increment > 0 { worker.commit_checkin_counter(uid, staged, activity_id, counter, increment)?; }
            else { worker.append_player_result(uid, now, OP_ACTIVITY_CHECKIN, staged)?; }
            Ok(reply)
        })
    }
    /// 规则只追加消息，当前响应取走新增部分，后台积压仍由账号同步投递。
    pub(super) fn commit_event_request(
        &mut self, uid: &str, now: i64, operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_reward_request(uid, now, operation, Self::with_request_notices(action))
    }

    fn with_request_notices(
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult {
        move |player, package| {
            let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
            let mut reply = action(player, package)?;
            let messages = notices.take(&mut player.player)?;
            if !messages.is_empty() {
                reply.bytes = crate::response_push::attach(&reply.bytes, messages, true)?.into();
            }
            Ok(reply)
        }
    }

    pub(super) fn commit_current_mission_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        self.commit_event_request(uid, now, operation, |player, package| {
            if let Some(package) = package { dtnext_rules::mission::refresh_mission_period(&mut player.player, package, now)?; }
            action(player, package)
        })
    }
    pub(super) fn commit_campaign_request(&mut self, uid: &str, now: i64, op: u16, missing_package: &'static str, action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, Vec<u8>), ShardError>) -> ShardResult {
        let package = self.resources.package.clone().ok_or_else(|| ShardError::internal(missing_package))?;
        self.commit_event_request(uid, now, op, |staged, _| {
            action(staged, &package).map(|(_, body)| ShardReply::plain(body))
        })
    }
    pub(super) fn commit_rlv2_scrap_request(&mut self, uid: &str, now: i64, op: u16, action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("content package unavailable"))?; action(staged, package)
        })
    }
    pub(super) fn commit_rlv2_progression_request(&mut self, uid: &str, now: i64, op: u16, action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, ShardReply), ShardError>) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("content package unavailable"))?;
            let snapshot = crate::rlv2::captures_transition(op).then(|| dtnext_rules::rlv2::PushSnapshot::capture(&mut staged.player)).flatten();
            let (changed, reply) = action(staged, package)?;
            if changed { crate::rlv2::attach_transition_pushes(reply, snapshot, &mut staged.player, package) } else { Ok(reply) }
        })
    }
    pub(super) fn commit_building_scope_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        scope_inst: Option<i64>,
        action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, op, move |staged, package| {
            if scope_inst.is_some_and(|id| !building::is_stationed_instance(&mut staged.player, id))
                || package.is_none()
            {
                return action(staged, package);
            }

            let original = staged.player.fork();
            initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
            let after_tick = staged.player.version();
            let reply = action(staged, package)?;
            // 业务未改变状态时，撤销单独的基建结算并按原状态重新生成回包。
            if after_tick != original.version() && staged.player.version() == after_tick {
                staged.player = original;
                return action(staged, package);
            }
            Ok(reply)
        })
    }
    pub(super) fn commit_recycle_request(&mut self, uid: &str, now: i64, op: u16, action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult) -> ShardResult {
        self.commit_event_request(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("content package unavailable"))?;
            action(staged, package)
        })
    }
    pub(super) fn commit_timed_building_request(&mut self, uid: &str, now: i64, op: u16, action: impl FnOnce(&mut PlayerWorker) -> ShardResult) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_event_request(uid, now, op, move |staged, package| {
            if package.is_some() {
                initialize_current_building_skill_scope(&mut staged.player, &resources, now)?;
            }
            action(staged)
        })
    }
}
