use std::sync::Arc;
use std::time::Instant;

use dtnext_manage::backend::{BackendResult, ControlError, ControlReply};
use dtnext_manage::{
    Backend, CaptureIngest, PartitionRead, PlayerList, PlayerMeta, SaveImport, SaveImportError,
    SaveImportMode, ShardStat,
};
use dtnext_net::capture::Capture;
use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
use dtnext_ops::{earned_progress, stronghold};
use dtnext_shard::{ControlHandle, ControlRequest, ControlRouter, ShardRouter};
use dtnext_social::{EditError, SocialStore};

mod control;
mod friends;

pub struct RouterBackend {
    controls: ControlRouter,
    capture: Arc<Capture>,
    social: SocialStore,
    local_desktop: bool,
    earned_progress_enabled: bool,
}

impl RouterBackend {
    pub fn new(
        router: &ShardRouter,
        capture: Arc<Capture>,
        social: SocialStore,
        local_desktop: bool,
        earned_progress_enabled: bool,
    ) -> Self {
        Self {
            controls: router.control_router(),
            capture,
            social,
            local_desktop,
            earned_progress_enabled,
        }
    }

    async fn partition(
        &self,
        uid: &str,
        key: &str,
        now: Option<i64>,
        trace_id: Option<&str>,
    ) -> BackendResult<PartitionRead> {
        self.query_player(uid, |uid, reply| ControlRequest::ReadPartition {
            uid,
            key: key.to_owned(),
            now,
            trace: trace_id.map(|id| (id.to_owned(), Instant::now())),
            reply,
        })
        .await
    }
}

async fn stats(handle: &ControlHandle) -> BackendResult<ShardStat> {
    control::query(handle, |reply| ControlRequest::Stats { reply }).await
}

macro_rules! route_edits {
    ($(
        $(mod $module:ident;)?
        fn $name:ident($($arg:ident: $ty:ty $(=> $owned:ty)?),+)
            -> $result:ty => $variant:ident, $handler:ident, $writes:expr;
    )+) => {
        $(async fn $name(&self, uid: &str, $($arg: $ty),+) -> ControlReply<$result> {
            self.command(uid, $writes, |reply| ControlRequest::$variant {
                uid: uid.to_owned(), $($arg: $arg.into(),)+ reply,
            }).await
        })+
    };
}

impl Backend for RouterBackend {
    dtnext_ops::player_edits!(route_edits);

    fn shard_count(&self) -> usize {
        self.controls.len()
    }

    async fn shard_stats(&self) -> BackendResult<Vec<ShardStat>> {
        let mut out = Vec::with_capacity(self.shard_count());
        self.read_shards(
            |handle| async move { stats(&handle).await },
            |stat| out.push(stat),
        )
        .await?;
        out.sort_unstable_by_key(|stat| stat.id);
        Ok(out)
    }

    async fn shard_stat(&self, id: usize) -> BackendResult<Option<ShardStat>> {
        match self.controls.handle_at(id) {
            Some(handle) => stats(handle).await.map(Some),
            None => Ok(None),
        }
    }

    async fn list_players(&self, prefix: &str, limit: usize) -> BackendResult<PlayerList> {
        let mut page = PlayerList::default();
        self.read_shards(
            |handle| {
                let prefix = prefix.to_owned();
                async move {
                    control::read(&handle, |reply| ControlRequest::ListPlayers {
                        prefix, limit, reply,
                    })
                    .await
                }
            },
            |shard| {
                page.total += shard.total;
                page.entries.extend(shard.entries);
                page.entries.sort_unstable_by(|a, b| a.uid.cmp(&b.uid));
                page.entries.truncate(limit);
            },
        )
        .await?;
        Ok(page)
    }

    async fn player_meta(&self, uid: &str) -> BackendResult<Option<PlayerMeta>> {
        self.query_player(uid, |uid, reply| ControlRequest::PlayerMeta { uid, reply })
            .await
    }

    async fn timeline(
        &self,
        uid: &str,
        query: dtnext_ops::control::TimelineQuery,
    ) -> BackendResult<dtnext_ops::control::TimelineResult> {
        self.query_player(uid, |uid, reply| ControlRequest::Timeline { uid, query, reply })
            .await
    }

    async fn read_partition(
        &self,
        uid: &str,
        key: &str,
        now: i64,
        trace_id: Option<&str>,
    ) -> BackendResult<PartitionRead> {
        let projected_at = key.starts_with("journey").then_some(now);
        self.partition(uid, key, projected_at, trace_id).await
    }

    async fn stronghold_admin(
        &self,
        now: i64,
        command: stronghold::Command,
    ) -> ControlReply<stronghold::Result> {
        let writes = matches!(&command, stronghold::Command::Close { .. });
        // 跨分片房间共用一份日志，固定投递到同一个有界队列。
        self.command("stronghold-admin", writes, |reply| ControlRequest::StrongholdAdmin {
            now, command, reply,
        })
        .await
    }

    async fn stronghold_save(
        &self,
        uid: &str,
        now: i64,
        phase_now: i64,
        edit: Option<stronghold::SaveEdit>,
        request_id: &str,
    ) -> ControlReply<stronghold::SaveResult> {
        if !self.local_desktop && edit.as_ref().is_some_and(|edit| edit.edits_round()) {
            return Ok(Err(stronghold::SaveError::Unavailable));
        }
        let mut result = self
            .command(uid, edit.is_some(), |reply| ControlRequest::StrongholdSave {
                uid: uid.to_owned(),
                now,
                phase_now,
                edit,
                request_id: request_id.to_owned(),
                reply,
            })
            .await?;
        if !self.local_desktop {
            if let Ok(serde_json::Value::Object(view)) = &mut result {
                view.remove("roundEditor");
            }
        }
        Ok(result)
    }

    async fn friend_list(&self, uid: &str) -> BackendResult<Option<serde_json::Value>> {
        if self.player_meta(uid).await?.is_none() {
            return Ok(None);
        }
        Ok(Some(self.friend_list_view(uid).await))
    }

    async fn friend_edit(
        &self,
        uid: &str,
        clock: dtnext_config::clock::Clock,
        operation: &serde_json::Value,
    ) -> ControlReply<Result<(), String>> {
        let meta = self
            .player_meta(uid)
            .await
            .map_err(|_| ControlError::NotAdmitted)?;
        if meta.is_none() {
            return Ok(Err("本机存档尚无此玩家".into()));
        }
        let command = match friends::parse_edit(uid, operation) {
            Ok(command) => command,
            Err(message) => return Ok(Err(message.to_owned())),
        };
        match self
            .social
            .edit(uid, command, clock.server_time_seconds(), false)
            .await
        {
            Ok(_) => Ok(Ok(())),
            Err(EditError::Rejected(reason)) => Ok(Err(reason.message())),
            Err(EditError::Shard(_) | EditError::Unavailable) => Err(ControlError::NotAdmitted),
            Err(EditError::WriteUnconfirmed) => Err(ControlError::OutcomeUnknown),
        }
    }

    async fn read_replay(&self, uid: &str, stage_id: &str) -> BackendResult<Option<String>> {
        self.query_player(uid, |uid, reply| ControlRequest::ReadReplay {
            uid,
            stage_id: stage_id.to_owned(),
            reply,
        })
        .await
    }

    async fn earned_progress(
        &self,
        uid: &str,
        now: i64,
        input: Option<earned_progress::Claim>,
    ) -> ControlReply<earned_progress::Result> {
        if !self.earned_progress_enabled || uid != "1" {
            return Ok(Err(earned_progress::Error::Unavailable));
        }
        self.command(uid, input.is_some(), |reply| ControlRequest::EarnedProgress {
            uid: uid.to_owned(),
            now,
            input,
            reply,
        })
        .await
    }

    async fn import_save(
        &self,
        uid: &str,
        body: bytes::Bytes,
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        self.submit_import(uid, body, mode).await
    }

    async fn capture_list(&self, query: CaptureQuery) -> CapturePage<CaptureSummary> {
        self.capture.list(&query)
    }

    async fn capture_export(&self) -> CapturePage<CaptureRecord> {
        self.capture.export()
    }

    async fn capture_get(&self, seq: u64) -> Option<CaptureRecord> {
        self.capture.get(seq)
    }

    async fn capture_clear(&self) -> usize {
        self.capture.clear()
    }

    async fn capture_ingest(&self, batch: CaptureIngest) -> usize {
        self.capture.ingest(batch)
    }
}
