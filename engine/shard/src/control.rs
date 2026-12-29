mod base_plan_snapshot;
mod earned_progress;
mod journey;
mod replay;

use crate::*;
use dtnext_ops as ops;
use dtnext_ops::control::{
    PartitionRead, PlayerList, PlayerMeta, SaveImport, SaveImportMode, ShardStat,
};
use std::time::Instant;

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

macro_rules! control_requests {
    (@now) => { 0 };
    (@now now = $value:ident, $($rest:tt)*) => { Option::<i64>::from($value).unwrap_or_default() };
    (@now $field:ident = $value:ident, $($rest:tt)*) => { control_requests!(@now $($rest)*) };
    (@field $ty:ty) => { $ty };
    (@field $ty:ty => $owned:ty) => { $owned };
    (@pass $arg:ident) => { $arg };
    (@pass $arg:ident => $owned:ty) => { &$arg };
    ($(
        $(mod $module:ident;)?
        fn $name:ident($($arg:ident: $ty:ty $(=> $owned:ty)?),+)
            -> $result:ty => $variant:ident, $handler:ident, $writes:expr;
    )+ ; $($other:tt)*) => {
        $($(mod $module;)?)+
        control_requests! {
            $($other)*
            $($variant {
                uid: String, $($arg: control_requests!(@field $ty $(=> $owned)?)),+
            } -> $result => $handler(&uid, $(control_requests!(@pass $arg $(=> $owned)?)),+);)+
        }
    };
    ($(
        $(#[$doc:meta])* $variant:ident {
            $($(#[$attr:meta])* $field:ident: $ty:ty),* $(,)?
        } -> $result:ty => $handler:ident($($arg:expr),* $(,)?);
    )+) => {
        /// 管理线程通过独立的有界队列交给所属分片执行，不持有玩家状态。
        pub enum ControlRequest {
            $($(#[$doc])* $variant {
                $($(#[$attr])* $field: $ty,)*
                reply: oneshot::Sender<$result>,
            },)+
        }

        impl ShardWorker {
            pub(super) fn handle_control(&mut self, req: ControlRequest) {
                // 只在开始前检查取消；一旦进入处理函数，写入仍须完成提交或回滚。
                let cancelled = match &req {
                    $(ControlRequest::$variant { reply, .. } => reply.is_closed(),)+
                };
                if cancelled {
                    if let ControlRequest::ReadPartition { trace: Some((id, queued)), .. } = req {
                        tracing::debug!(trace_id = %id, queue_us = read_timing::micros(queued.elapsed()),
                            "desktop save partition cancelled in queue");
                    }
                    return;
                }
                match req {
                    $(ControlRequest::$variant { $($field,)* reply } => {
                        let origin = crate::execution::RequestOrigin {
                            source: crate::execution::Source::Control,
                            command: stringify!($variant),
                            now: control_requests!(@now $($field = $field,)*),
                        };
                        let result = self.in_request(origin, |worker| worker.$handler($($arg),*));
                        let _ = reply.send(result);
                    })+
                }
            }
        }
    };
}

ops::player_edits! {
    control_requests;
    Stats {} -> ControlResult<ShardStat> => control_stats();
    ListPlayers { prefix: String, limit: usize } -> PlayerList
        => control_list_players(&prefix, limit);
    PlayerMeta { uid: String } -> ControlResult<Option<PlayerMeta>>
        => control_player_meta(&uid);
    Timeline { uid: String, query: ops::control::TimelineQuery }
        -> ControlResult<ops::control::TimelineResult> => control_timeline(&uid, query);
    ReadPartition {
        uid: String, key: String,
        /// Only supplied for business-time player projections by the authenticated read handler.
        now: Option<i64>, trace: Option<(String, Instant)>,
    } -> ControlResult<PartitionRead> => control_partition(&uid, &key, now, trace);
    StrongholdAdmin { now: i64, command: ops::stronghold::Command } -> ops::stronghold::Result
        => control_stronghold_admin(command, now);
    StrongholdSave {
        uid: String, now: i64, phase_now: i64, edit: Option<ops::stronghold::SaveEdit>, request_id: String,
    } -> ops::stronghold::SaveResult => control_stronghold_save(&uid, now, phase_now, edit, &request_id);
    ReadReplay { uid: String, stage_id: String } -> ControlResult<Option<String>>
        => control_read_replay(&uid, &stage_id);
    EarnedProgress { uid: String, now: i64, input: Option<ops::earned_progress::Claim> }
        -> ops::earned_progress::Result => control_earned_progress(&uid, now, input);
    ImportSave { uid: String, body: Bytes, mode: SaveImportMode }
        -> std::result::Result<SaveImport, SaveImportError> => control_import_save(&uid, &body, mode);
    PreparePlayerTemplate { uid: String, template: dtnext_rules::SaveTemplate, now: i64 }
        -> anyhow::Result<bool> => control_prepare_player_template(&uid, template, now);
    ClaimEarnedRecordRestoration { uid: String, now: i64 }
        -> anyhow::Result<usize> => control_claim_earned_record_restoration(&uid, now);
}

impl ShardWorker {
    fn control_stronghold_admin(&self, command: ops::stronghold::Command, now: i64) -> ops::stronghold::Result {
        self.resources.autochess_rooms.as_ref()
            .ok_or(ops::stronghold::Error::Unavailable)
            .and_then(|rooms| rooms.admin(command, now))
    }

    fn control_partition(
        &mut self, uid: &str, key: &str, now: Option<i64>, trace: Option<(String, Instant)>,
    ) -> ControlResult<PartitionRead> {
        if let Some((id, enqueued_at)) = trace {
            let started = Instant::now();
            let mut timing = PartitionTiming {
                id,
                queue_us: read_timing::micros(started.duration_since(enqueued_at)),
                ..Default::default()
            };
            let result = self.control_read_partition(uid, key, now, Some(&mut timing));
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
            self.control_read_partition(uid, key, now, None)
                .map(|bytes| PartitionRead { bytes, timing: None })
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

    fn control_list_players(&self, prefix: &str, limit: usize) -> PlayerList {
        self.social_directory.list_players(self.shard_id, prefix, limit)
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
            return replay::replay_index(&mut player.player, uid, rules).map(Some);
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
