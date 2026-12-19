use crate::*;

/// 管理面输入校验：uid / 分区键不能为空，长度上限 64 字符。
pub(super) fn validate_control_token(value: &str, what: &str) -> std::result::Result<(), ControlError> {
    if value.is_empty() {
        return Err(ControlError::new(format!("{what} must not be empty")));
    }
    if value.chars().count() > 64 {
        return Err(ControlError::new(format!("{what} too long (max 64 chars)")));
    }
    Ok(())
}

impl ShardWorker {
    /// 在所属分片执行一条管理面控制命令。
    pub(super) fn handle_control(&mut self, req: ControlRequest) {
        match req {
            ControlRequest::Ping { reply } => {
                let _ = reply.send(Ok(ControlReply::Pong));
            }
            ControlRequest::Stats { reply } => {
                let _ = reply.send(Ok(ControlReply::Stats(self.control_stats())));
            }
            ControlRequest::ListPlayers { prefix, limit, reply } => {
                let _ = reply.send(Ok(self.control_list_players(&prefix, limit)));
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
                    result.map(|reply| match reply {
                        ControlReply::Partition(bytes) => ControlReply::TimedPartition { bytes, timing },
                        reply => reply,
                    })
                } else {
                    self.control_read_partition(&uid, &key, now, None)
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
            ControlRequest::PrepareManagedBaseOfficeMeeting {
                uid, now, expected_storage_sha256, expected_content_hash, office_slot, reply,
            } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_prepare_managed_base(
                        &uid, now, expected_storage_sha256, &expected_content_hash, office_slot.as_deref(),
                    ));
                }
            }
            ControlRequest::PrepareManagedFullBase {
                uid, now, expected_storage_sha256, expected_content_hash, mark_local_sandbox, reply,
            } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_prepare_managed_full_base(
                        &uid, now, expected_storage_sha256, &expected_content_hash, mark_local_sandbox,
                    ));
                }
            }
            ControlRequest::PrepareVersionTestSave { uid, now, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_prepare_version_test_save(&uid, now));
                }
            }
        }
    }

    /// 分片概要：只做计数/元数据读取，不动玩家状态。
    fn control_stats(&self) -> ControlStats {
        let (store_ok, wal_bytes, log_dir) = match self.store.as_ref() {
            Some(store) => {
                let status = store.status();
                (status.usable, status.wal_bytes, Some(status.log_dir))
            }
            None => (false, 0, None),
        };
        ControlStats {
            players: self.players.len(),
            max_players: self.max_players,
            store_ok,
            wal_bytes,
            log_dir,
        }
    }

    /// 统计所有驻留匹配项，只保留字典序最小的一页。
    fn control_list_players(&self, prefix: &str, limit: usize) -> ControlReply {
        let limit = limit.clamp(1, 10_000);
        let mut matches = std::collections::BinaryHeap::with_capacity(limit);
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
        let uids = matches.into_sorted_vec().into_iter().cloned().collect();
        ControlReply::Players { uids, total }
    }

    /// 单个玩家详情允许物化存档，列表查询不能借此批量改变 LRU。
    fn control_player_meta(&mut self, uid: &str) -> ControlResult {
        validate_control_token(uid, "uid")?;
        if !self.known_player(uid).map_err(|err| ControlError::new(err.to_string()))? {
            return Ok(ControlReply::PlayerMeta(None));
        }
        let player = self
            .player_mut(uid)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        let version = player.player.version();
        let partitions = player.player.partition_keys().map(str::to_owned).collect();
        Ok(ControlReply::PlayerMeta(Some(ControlPlayerMeta {
            uid: uid.to_owned(),
            version,
            partitions,
        })))
    }

    /// 读单个分区的完整 JSON 字节；分区不存在回 None，超过 1 MiB 回错误。
    fn control_read_partition(
        &mut self, uid: &str, key: &str, now: Option<i64>, timing: Option<&mut PartitionTiming>,
    ) -> ControlResult {
        validate_control_token(uid, "uid")?;
        validate_control_token(key, "partition key")?;
        let (database, rules) = match timing {
            Some(timing) => (Some(&mut timing.database), Some(&mut timing.rules)),
            None => (None, None),
        };
        let mut database = database;
        if !self.known_player_timed(uid, database.as_deref_mut())
            .map_err(|err| ControlError::new(err.to_string()))?
        {
            return Ok(ControlReply::Partition(None));
        }
        if let Some(now) = now.filter(|_| key.starts_with("journey")) {
            return self.read_player_journey(uid, key, now, database, rules);
        }
        if key == "basePlanSnapshot" {
            let resources = self.resources.clone();
            let player = self.player_mut(uid)
                .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
            let bytes = base_plan_snapshot::read(&mut player.player, &resources)
                .map_err(|err| ControlError::new(err.to_string()))?;
            return Ok(ControlReply::Partition(bytes));
        }
        let package = matches!(key, "buildingOverview" | "rlv2Overview").then(|| self.resources.package.clone()).flatten();
        let player = self
            .player_mut_timed(uid, database)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        if key == "managedMaxedDisplay" {
            // This is only a derived eligibility bit. Never return the private
            // roster marker, extension partition or any player preferences.
            let mut stored = player.player.fork();
            let bytes = if dtnext_rules::is_managed_maxed_sandbox(&mut stored) {
                b"true".to_vec()
            } else {
                b"false".to_vec()
            };
            return Ok(ControlReply::Partition(Some(bytes)));
        }
        // Expose just the stored draw history, not the rest of the private extension partition.
        if key == "gachaHistory" {
            let bytes = serde_json::to_vec(&advanced_gacha::read_history(&mut player.player))
                .map_err(|error| ControlError::new(error.to_string()))?;
            if bytes.len() > 1024 * 1024 {
                return Err(ControlError::new("gacha history too large"));
            }
            return Ok(ControlReply::Partition(Some(bytes)));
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
            return Ok(ControlReply::Partition(Some(bytes)));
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
            return Ok(ControlReply::Partition(Some(bytes)));
        }
        if key == "replayIndex" {
            return operator_replay::replay_index(&mut player.player, uid, rules);
        }
        let mut out = Vec::new();
        if !player.player.append_partition_json(key, &mut out) {
            return Ok(ControlReply::Partition(None));
        }
        // 单分区上限 1 MiB：正常分区（如 dungeon 约 263KB）不会触发，超限视为存档异常。
        if out.len() > 1024 * 1024 {
            return Err(ControlError::new("partition too large"));
        }
        Ok(ControlReply::Partition(Some(out)))
    }
}
