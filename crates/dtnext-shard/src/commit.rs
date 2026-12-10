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

impl ShardWorker {
    pub(super) fn commit_staged_request<T>(
        &mut self, uid: &str,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<T, ShardError>,
        before_publish: impl FnOnce(&mut Self, &mut PlayerState, T) -> ShardResult,
    ) -> ShardResult {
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
        if self.store.is_none() { return Ok(()); }
        let current = &mut self.players.get_mut(uid).expect("player was prepared").player;
        let partitions = persist::changed_partitions(current, staged);
        if !partitions.is_empty() {
            let bytes = crate::partition_wal::encode(operation, partitions).map_err(anyhow_to_shard)?;
            if let Some(store) = self.store.as_mut() {
                store.append_with_durability(now, uid, crate::partition_wal::OP_APPLIED, &bytes, durability).map_err(anyhow_to_shard)?;
            }
        }
        Ok(())
    }

    pub(super) fn commit_user_request_checked(&mut self, uid: &str, now: i64, operation: u16, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_partitions(uid, now, operation, AppendDurability::Flush, action)
    }
    pub(super) fn commit_user_partitions(&mut self, uid: &str, now: i64, operation: u16, durability: AppendDurability, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            worker.append_player_result_durable(uid, now, operation, staged, durability)?;
            Ok(reply)
        })
    }
    pub(super) fn commit_operator_growth_request(&mut self, uid: &str, now: i64, operation: u16, char_inst_id: i64, action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, operation, move |staged, package| {
            let original = staged.player.fork();
            let stationed = building::is_stationed_instance(&mut staged.player, char_inst_id);
            let before = staged.player.version();
            if stationed && package.is_some() { initialize_current_building_skill_scope(&mut staged.player, &resources, now)?; }
            let after = staged.player.version();
            let reply = action(staged, package)?;
            if after != before && staged.player.version() == after { staged.player = original; return action(staged, package); }
            Ok(reply)
        })
    }
    pub(super) fn commit_activity_vote_request(&mut self, uid: &str, now: i64, activity_id: &str, taste_choice: i64, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        let (counter, field) = match taste_choice { 1 => ("sweet", "sweetVote"), 2 => ("salty", "saltyVote"), _ => return self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, action) };
        self.commit_staged_request(uid, action, |worker, staged, reply| {
            let current = &mut worker.players.get_mut(uid).expect("prepared vote player").player;
            let read = |state: &mut PlayerState| state.get(&["activity", "CHECKIN_VS", activity_id]).and_then(|v| v.get(field).and_then(serde_json::Value::as_i64)).unwrap_or(0);
            let increment = read(staged).saturating_sub(read(current));
            if increment > 0 { worker.commit_checkin_counter(uid, staged, activity_id, counter, increment)?; }
            else { worker.append_player_result(uid, now, OP_ACTIVITY_CHECKIN, staged)?; }
            Ok(reply)
        })
    }
    pub(super) fn commit_current_mission_request(&mut self, uid: &str, now: i64, operation: u16, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, operation, |player, package| {
            if let Some(package) = package { dtnext_rules::mission::refresh_mission_period(&mut player.player, package, now)?; }
            action(player, package)
        })
    }
    pub(super) fn commit_medal_request(&mut self, uid: &str, now: i64, record: persist::MedalRecord, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, record as u16, action)
    }
    pub(super) fn commit_campaign_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, missing_package: &'static str, action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, Vec<u8>), ShardError>) -> ShardResult {
        let package = self.resources.package.clone().ok_or_else(|| ShardError::internal(missing_package))?;
        self.commit_user_request_checked(uid, now, op, |staged, _| { let (_, body) = action(staged, &package)?; Self::tower_bytes(body) })
    }
    pub(super) fn commit_prepared_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, action)
    }
    pub(super) fn commit_prepared_request_checked(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, action)
    }
    pub(super) fn commit_changed_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> Result<(bool, ShardReply), ShardError>) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| action(staged, package).map(|(_, reply)| reply))
    }
    pub(super) fn commit_rlv2_scrap_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("content package unavailable"))?; action(staged, package)
        })
    }
    pub(super) fn commit_rlv2_progression_request(&mut self, uid: &str, now: i64, op: u16, payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, ShardReply), ShardError>) -> ShardResult {
        let failure_revision = op == persist::OP_RLV2_CREATE_GAME && payload["theme"].as_str() == Some("rogue_6");
        self.commit_user_request_checked(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("content package unavailable"))?;
            let snapshot = crate::rlv2::captures_transition(op).then(|| dtnext_rules::rlv2::PushSnapshot::capture(&mut staged.player)).flatten();
            if failure_revision { dtnext_rules::ext::ext_set_i64(&mut staged.player, &["rlv2", "failureRecordingRevision"], 1)?; }
            let (changed, reply) = action(staged, package)?;
            if changed { crate::rlv2::attach_transition_pushes(reply, snapshot, &mut staged.player, package) } else { Ok(reply) }
        })
    }
    pub(super) fn commit_building_scope_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, scope_inst: Option<i64>, action: impl Fn(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, op, move |staged, package| {
            let initialize = scope_inst.is_none_or(|inst| building::is_stationed_instance(&mut staged.player, inst));
            let original = staged.player.fork();
            let before = staged.player.version();
            if initialize && package.is_some() { initialize_current_building_skill_scope(&mut staged.player, &resources, now)?; }
            let after = staged.player.version();
            let reply = action(staged, package)?;
            if initialize && after != before && staged.player.version() == after { staged.player = original; return action(staged, package); }
            Ok(reply)
        })
    }
    pub(super) fn commit_recycle_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| { let package = package.ok_or_else(|| ShardError::unavailable("content package unavailable"))?; action(staged, package) })
    }
    pub(super) fn commit_timed_building_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker) -> ShardResult) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, now, op, move |staged, package| {
            if package.is_some() { initialize_current_building_skill_scope(&mut staged.player, &resources, now)?; } action(staged)
        })
    }
    pub(super) fn commit_gacha_request(&mut self, uid: &str, now: i64, op: u16, action: impl FnOnce(&mut PlayerWorker, &mut Option<serde_json::Value>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, _| action(staged, &mut None))
    }
    pub(super) fn commit_story_request(&mut self, uid: &str, now: i64, op: u16, _payload: serde_json::Value, action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, action)
    }
}