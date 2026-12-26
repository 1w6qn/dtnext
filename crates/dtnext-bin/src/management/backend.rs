use std::sync::Arc;
use std::time::{Duration, Instant};

use dtnext_manage::backend::{ControlError, ControlReply};
use dtnext_manage::{
    Backend, BackendError, CaptureIngest, PartitionRead, PlayerList, PlayerMeta, SaveImport,
    SaveImportError, SaveImportMode, ShardStat,
};
use dtnext_net::capture::Capture;
use dtnext_ops::capture::{CapturePage, CaptureQuery, CaptureRecord, CaptureSummary};
use dtnext_shard::{ControlHandle, ControlRequest, ControlResult, ControlRouter, ShardRouter};
use dtnext_social::{EditError, SocialStore};

mod friends;

const CONTROL_TIMEOUT: Duration = Duration::from_millis(1500);

pub struct RouterBackend {
    controls: ControlRouter,
    capture: Arc<Capture>,
    social: SocialStore,
    local_desktop: bool,
    earned_progress_enabled: bool,
}

impl RouterBackend {
    pub fn new(
        router: &ShardRouter, capture: Arc<Capture>, social: SocialStore,
        local_desktop: bool, earned_progress_enabled: bool,
    ) -> Self {
        Self {
            controls: router.control_router(),
            capture,
            social,
            local_desktop,
            earned_progress_enabled,
        }
    }
}

async fn control<T>(
    handle: &ControlHandle,
    make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> ControlRequest,
) -> Result<T, BackendError> {
    tokio::time::timeout(CONTROL_TIMEOUT, async {
        let (reply, response) = tokio::sync::oneshot::channel();
        handle.send(make(reply)).await
            .map_err(|err| BackendError(format!("shard control send failed: {err}")))?;
        response.await.map_err(|_| BackendError("shard control channel closed".into()))
    })
    .await
    .map_err(|_| BackendError("shard control timeout".into()))?
}

async fn control_command<T>(
    handle: &ControlHandle, writes: bool,
    make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> ControlRequest,
) -> ControlReply<T> {
    if !writes {
        return control(handle, make).await.map_err(|_| ControlError::Unavailable);
    }
    let (reply, response) = tokio::sync::oneshot::channel();
    // Only admission may time out. Once accepted the owner may commit after the UI disconnects.
    tokio::time::timeout(CONTROL_TIMEOUT, handle.send(make(reply))).await
        .map_err(|_| ControlError::NotAdmitted)?
        .map_err(|_| ControlError::NotAdmitted)?;
    response.await.map_err(|_| ControlError::OutcomeUnknown)
}

async fn query<T>(
    handle: &ControlHandle,
    make: impl FnOnce(tokio::sync::oneshot::Sender<ControlResult<T>>) -> ControlRequest,
) -> Result<T, BackendError> {
    control(handle, make).await?.map_err(|err| BackendError(format!("shard control error: {err}")))
}

async fn stats(handle: &ControlHandle) -> Result<ShardStat, BackendError> {
    query(handle, |reply| ControlRequest::Stats { reply }).await
}

async fn read_partition_control(
    handle: &ControlHandle, uid: &str, key: &str, now: Option<i64>, trace_id: Option<&str>,
) -> Result<PartitionRead, BackendError> {
    query(handle, |reply| ControlRequest::ReadPartition {
        uid: uid.to_string(), key: key.to_string(), now,
        trace: trace_id.map(|id| (id.to_owned(), Instant::now())),
        reply,
    }).await
}

macro_rules! route_edits {
    ($(
        $(mod $module:ident;)?
        fn $name:ident($($arg:ident: $ty:ty $(=> $owned:ty)?),+)
            -> $result:ty => $variant:ident, $handler:ident, $writes:expr;
    )+) => {
        $(async fn $name(&self, uid: &str, $($arg: $ty),+) -> ControlReply<$result> {
            control_command(self.controls.handle_for(uid), $writes, |reply| ControlRequest::$variant {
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

    async fn shard_stats(&self) -> Result<Vec<ShardStat>, BackendError> {
        let mut reads = tokio::task::JoinSet::new();
        for handle in self.controls.iter().cloned() {
            reads.spawn(async move { stats(&handle).await });
        }
        let mut out = Vec::with_capacity(reads.len());
        while let Some(result) = reads.join_next().await {
            out.push(result.map_err(|err| BackendError(err.to_string()))??);
        }
        out.sort_unstable_by_key(|stat| stat.id);
        Ok(out)
    }

    async fn shard_stat(&self, id: usize) -> Result<Option<ShardStat>, BackendError> {
        match self.controls.handle_at(id) {
            Some(handle) => stats(handle).await.map(Some),
            None => Ok(None),
        }
    }

    async fn list_players(&self, prefix: &str, limit: usize) -> Result<PlayerList, BackendError> {
        let mut reads = tokio::task::JoinSet::new();
        for handle in self.controls.iter().cloned() {
            let prefix = prefix.to_owned();
            reads.spawn(async move {
                control(&handle, |reply| ControlRequest::ListPlayers { prefix, limit, reply }).await
            });
        }
        let mut page = PlayerList::default();
        while let Some(result) = reads.join_next().await {
            let shard = result.map_err(|err| BackendError(err.to_string()))??;
            page.total += shard.total;
            page.entries.extend(shard.entries);
            page.entries.sort_unstable_by(|a, b| a.uid.cmp(&b.uid));
            page.entries.truncate(limit);
        }
        Ok(page)
    }

    async fn player_meta(&self, uid: &str) -> Result<Option<PlayerMeta>, BackendError> {
        query(self.controls.handle_for(uid), |reply| ControlRequest::PlayerMeta {
            uid: uid.to_owned(), reply,
        }).await
    }

    async fn read_partition(
        &self, uid: &str, key: &str, now: i64, trace_id: Option<&str>,
    ) -> Result<PartitionRead, BackendError> {
        let handle = self.controls.handle_for(uid);
        read_partition_control(handle, uid, key, key.starts_with("journey").then_some(now), trace_id).await
    }

    async fn stronghold_admin(
        &self,
        now: i64,
        command: dtnext_ops::stronghold::Command,
    ) -> ControlReply<dtnext_ops::stronghold::Result> {
        let writes = matches!(&command, dtnext_ops::stronghold::Command::Close { .. });
        // Cross-shard cooperative rooms share one durable journal. A single control
        // lane avoids redundant disk scans and keeps the same bounded queue.
        control_command(self.controls.handle_for("stronghold-admin"), writes,
            |reply| ControlRequest::StrongholdAdmin { now, command, reply }).await
    }

    async fn friend_list(&self, uid: &str) -> Result<Option<serde_json::Value>, BackendError> {
        if self.player_meta(uid).await?.is_none() { return Ok(None); }
        Ok(Some(self.friend_list_view(uid).await))
    }

    async fn friend_edit(
        &self, uid: &str, clock: dtnext_config::clock::Clock, operation: &serde_json::Value,
    ) -> ControlReply<Result<(), String>> {
        if self.player_meta(uid).await.map_err(|_| ControlError::NotAdmitted)?.is_none() { return Ok(Err("本机存档尚无此玩家".into())); }
        let command = match friends::parse_edit(uid, operation) {
            Ok(command) => command,
            Err(message) => return Ok(Err(message.to_owned())),
        };
        match self.social.edit(uid, command, clock.server_time_seconds(), false).await {
            Ok(_) => Ok(Ok(())),
            Err(EditError::Rejected(reason)) => Ok(Err(reason.message())),
            Err(EditError::Shard(_) | EditError::Unavailable) => Err(ControlError::NotAdmitted),
            Err(EditError::WriteUnconfirmed) => Err(ControlError::OutcomeUnknown),
        }
    }

    async fn read_replay(&self, uid: &str, stage_id: &str) -> Result<Option<String>, BackendError> {
        query(self.controls.handle_for(uid), |reply| ControlRequest::ReadReplay {
            uid: uid.to_owned(), stage_id: stage_id.to_owned(), reply,
        }).await
    }

    async fn stronghold_save(
        &self, uid: &str, now: i64, phase_now: i64, edit: Option<dtnext_ops::stronghold::SaveEdit>,
        request_id: &str,
    ) -> ControlReply<dtnext_ops::stronghold::SaveResult> {
        use dtnext_ops::stronghold::SaveError;
        if !self.local_desktop && edit.as_ref().is_some_and(|edit| edit.edits_round()) {
            return Ok(Err(SaveError::Unavailable));
        }
        let view = control_command(self.controls.handle_for(uid), edit.is_some(), |reply| ControlRequest::StrongholdSave {
            uid: uid.to_owned(), now, phase_now, edit, request_id: request_id.to_owned(), reply,
        }).await?;
        Ok(view.map(|mut view| {
            if !self.local_desktop {
                view.as_object_mut().map(|view| view.remove("roundEditor"));
            }
            view
        }))
    }

    async fn earned_progress(
        &self, uid: &str, now: i64, input: Option<dtnext_ops::earned_progress::Claim>,
    ) -> ControlReply<dtnext_ops::earned_progress::Result> {
        use dtnext_ops::earned_progress::Error;
        if !self.earned_progress_enabled || uid != "1" {
            return Ok(Err(Error::Unavailable));
        }
        control_command(self.controls.handle_for(uid), input.is_some(), |reply| ControlRequest::EarnedProgress {
            uid: uid.to_owned(), now, input, reply,
        }).await
    }

    async fn import_save(
        &self,
        uid: &str,
        body: bytes::Bytes,
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        use dtnext_shard::SaveImportError as ShardError;
        let (reply, result) = tokio::sync::oneshot::channel();
        self.controls
            .handle_for(uid)
            .try_send(ControlRequest::ImportSave {
                uid: uid.to_owned(),
                body,
                mode,
                reply,
            })
            .map_err(|err| SaveImportError::Unavailable(BackendError(err)))?;
        // 提交成功与否由分片确认。读路径的短超时会让客户误以为可重试覆盖。
        match result.await {
            Ok(Ok(import)) => Ok(import),
            Ok(Err(ShardError::Invalid(message))) => Err(SaveImportError::Invalid(message)),
            Ok(Err(ShardError::Conflict(message))) => Err(SaveImportError::Conflict(message)),
            Ok(Err(ShardError::Storage(err))) => Err(SaveImportError::Unavailable(BackendError(
                format!("{err:#}"),
            ))),
            Ok(Err(ShardError::OutcomeUnknown)) | Err(_) => Err(SaveImportError::OutcomeUnknown),
        }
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
