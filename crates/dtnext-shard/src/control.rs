use crate::*;
use dtnext_ops::control::{PartitionRead, PlayerList, PlayerListEntry, PlayerMeta, ShardStat};

const MAX_CONTROL_TOKEN_CHARS: usize = 64;
const MAX_RAW_PARTITION_BYTES: usize = 1024 * 1024;

pub(super) fn validate_control_token(value: &str, what: &str) -> std::result::Result<(), ControlError> {
    if value.is_empty() {
        return Err(ControlError::new(format!("{what} must not be empty")));
    }
    if value.chars().count() > MAX_CONTROL_TOKEN_CHARS {
        return Err(ControlError::new(format!("{what} too long (max {MAX_CONTROL_TOKEN_CHARS} chars)")));
    }
    Ok(())
}

impl ShardWorker {
    pub(super) fn handle_control(&mut self, req: ControlRequest) {
        match req {
            ControlRequest::Stats { reply } => {
                let _ = reply.send(self.control_stats());
            }
            ControlRequest::ListPlayers { prefix, limit, reply } => {
                let _ = reply.send(self.control_list_players(&prefix, limit));
            }
            ControlRequest::PlayerMeta { uid, reply } => {
                let _ = reply.send(self.control_player_meta(&uid));
            }
            ControlRequest::ReadPartition { uid, key, now, trace, reply } => {
                let response = if let Some((id, enqueued_at)) = trace {
                    let started = std::time::Instant::now();
                    let mut timing = PartitionTiming {
                        id,
                        queue_us: read_timing::micros(started.duration_since(enqueued_at)),
                        ..Default::default()
                    };
                    let result = self.control_read_partition(&uid, &key, now, Some(&mut timing));
                    timing.shard_us = read_timing::micros(started.elapsed());
                    // Failed or timed-out requests need correlation too, without emitting either
                    // the player key or the error text (which can include player data).
                    tracing::debug!(
                        trace_id = %timing.id, queue_us = timing.queue_us, shard_us = timing.shard_us,
                        database = ?timing.database, rules = ?timing.rules,
                        ok = result.is_ok(), "desktop save partition"
                    );
                    result.map(|bytes| PartitionRead { bytes, timing: Some(timing) })
                } else {
                    self.control_read_partition(&uid, &key, now, None)
                        .map(|bytes| PartitionRead { bytes, timing: None })
                };
                let _ = reply.send(response);
            }
            ControlRequest::StrongholdAdmin { now, command, reply } => {
                if !reply.is_closed() {
                    let result = self.resources.autochess_rooms.as_ref()
                        .ok_or(dtnext_ops::stronghold::Error::Unavailable)
                        .and_then(|rooms| rooms.admin(command, now));
                    let _ = reply.send(result);
                }
            }
            ControlRequest::StrongholdSave { uid, now, phase_now, edit, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_stronghold_save(&uid, now, phase_now, edit, &request_id));
                }
            }
            ControlRequest::OperatorGold { uid, edit, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_gold(&uid, edit, &request_id));
                }
            }
            ControlRequest::ReadReplay { uid, stage_id, reply } => {
                let _ = reply.send(self.control_read_replay(&uid, &stage_id));
            }
            ControlRequest::EditSquad { uid, now, squad_id, edit, reply } => {
                let _ = reply.send(self.control_edit_squad(&uid, now, squad_id, edit));
            }
            ControlRequest::EarnedProgress { uid, now, input, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_earned_progress(&uid, now, input));
                }
            }
            ControlRequest::EditBuildingRoom { uid, now, edit, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_edit_building_room(&uid, now, edit));
                }
            }
            ControlRequest::BuildingFastForward { uid, now, edit, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_building_fast_forward(&uid, now, edit));
                }
            }
            ControlRequest::OperatorBackup { uid, now, operation, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_backup(&uid, now, operation, &request_id));
                }
            }
            ControlRequest::OperatorMail { uid, now, operation, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_mail(&uid, now, operation, &request_id));
                }
            }
            ControlRequest::ImportSave { uid, body, mode, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_import_save(&uid, &body, mode));
                }
            }
            ControlRequest::ClaimEarnedRecordRestoration { uid, now, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_claim_earned_record_restoration(&uid, now));
                }
            }
            ControlRequest::PreparePlayerTemplate { uid, template, now, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_prepare_player_template(&uid, template, now));
                }
            }
        }
    }

    fn control_stats(&self) -> ControlResult<ShardStat> {
        let (store_ok, wal_bytes) = match &self.store {
            Some(store) => {
                let bytes = store.wal_bytes().map_err(|err| {
                    ControlError::new(format!("read shard {} WAL size: {err:#}", self.shard_id))
                })?;
                (store.wal_usable(), bytes)
            }
            None => (false, 0),
        };
        Ok(ShardStat { id: self.shard_id, players: self.players.len(), store_ok, wal_bytes })
    }

    /// 统计所有驻留匹配项，只保留字典序最小的一页。
    fn control_list_players(&self, prefix: &str, limit: usize) -> PlayerList {
        let mut matches = std::collections::BinaryHeap::with_capacity(limit.min(self.players.len()));
        let mut total = 0;
        for uid in self.players.keys().filter(|uid| uid.starts_with(prefix)) {
            total += 1;
            if matches.len() < limit {
                matches.push(uid);
            } else if let Some(mut last) = matches.peek_mut() {
                if uid < *last {
                    *last = uid;
                }
            }
        }
        let entries = matches.into_sorted_vec().into_iter()
            .map(|uid| PlayerListEntry { uid: uid.clone(), shard: self.shard_id })
            .collect();
        PlayerList { entries, total }
    }

    /// 单个玩家详情允许物化存档，列表查询不能借此批量改变 LRU。
    fn control_player_meta(&mut self, uid: &str) -> ControlResult<Option<PlayerMeta>> {
        validate_control_token(uid, "uid")?;
        if !self.known_player(uid).map_err(|err| ControlError::new(err.to_string()))? {
            return Ok(None);
        }
        let player = self
            .player_mut(uid)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        let version = player.player.version();
        let partitions = player.player.partition_keys().map(str::to_owned).collect();
        Ok(Some(PlayerMeta {
            shard: self.shard_id,
            uid: uid.to_owned(),
            version,
            partitions,
        }))
    }

    fn control_read_partition(
        &mut self, uid: &str, key: &str, now: Option<i64>, timing: Option<&mut PartitionTiming>,
    ) -> ControlResult<Option<Vec<u8>>> {
        validate_control_token(uid, "uid")?;
        validate_control_token(key, "partition key")?;
        let (mut database, rules) = match timing {
            Some(timing) => (Some(&mut timing.database), Some(&mut timing.rules)),
            None => (None, None),
        };
        if !self.known_player_timed(uid, database.as_deref_mut())
            .map_err(|err| ControlError::new(err.to_string()))?
        {
            return Ok(None);
        }
        if let Some(now) = now {
            return self.read_player_journey(uid, key, now, database, rules);
        }
        if key == "basePlanSnapshot" {
            let resources = self.resources.clone();
            let player = self.player_mut(uid)
                .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
            let bytes = base_plan_snapshot::read(&mut player.player, &resources)
                .map_err(|err| ControlError::new(err.to_string()))?;
            return Ok(bytes);
        }
        let package = matches!(key, "buildingOverview" | "rlv2Overview").then(|| self.resources.package.clone()).flatten();
        let player = self
            .player_mut_timed(uid, database)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        if key == "gachaHistory" {
            let history = advanced_gacha::read_history(&mut player.player)
                .map_err(|error| ControlError::new(error.to_string()))?;
            let bytes = serde_json::to_vec(&history)
                .map_err(|error| ControlError::new(error.to_string()))?;
            if bytes.len() > MAX_RAW_PARTITION_BYTES {
                return Err(ControlError::new("gacha history too large"));
            }
            return Ok(Some(bytes));
        }
        if key == "buildingOverview" {
            let building = player.player.get(&["building"]).unwrap_or_default();
            let view = ReadPhase::observe(rules, || dtnext_rules::base_inspection::project(
                &building, package.as_deref(),
            ));
            let bytes = serde_json::to_vec(&view)
                .map_err(|error| ControlError::new(error.to_string()))?;
            if bytes.len() > 240 * 1024 {
                return Err(ControlError::new("building overview too large"));
            }
            return Ok(Some(bytes));
        }
        if key == "rlv2Overview" {
            let current = player.player.get(&["rlv2", "current"]).unwrap_or_default();
            use dtnext_rules::rlv2::inspection;
            let journey = dtnext_rules::ext::ext_get(&mut player.player, inspection::JOURNEY);
            let view = ReadPhase::observe(rules, || inspection::project_with_journey(
                &current, journey, package.as_ref().map(|pkg| pkg.content_hash.as_str()),
            ));
            let bytes = serde_json::to_vec(&view)
                .map_err(|error| ControlError::new(error.to_string()))?;
            return Ok(Some(bytes));
        }
        if key == "replayIndex" {
            return operator_replay::replay_index(&mut player.player, uid, rules).map(Some);
        }
        let mut out = Vec::new();
        if !player.player.append_partition_json(key, &mut out) {
            return Ok(None);
        }
        if out.len() > MAX_RAW_PARTITION_BYTES {
            return Err(ControlError::new("partition too large"));
        }
        Ok(Some(out))
    }
}
