//! 管理面后端：把 dtnext_manage::Backend 桥接到分片控制通道。
//!
//! 管理线程不直接持有玩家状态；所有读都经 ControlRequest 发到目标分片，
//! 由分片线程在玩家请求之间处理（公平性见 dtnext-shard 的 drain_control）。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use dtnext_manage::{
    Backend, BackendError, CaptureEntry, CaptureIngest, CaptureIngestItem, CaptureQuery,
    CaptureStats, PlayerListEntry, PlayerMeta, ShardStat,
};
use dtnext_net::capture::{Capture, CaptureRecord, IngestItem};
use dtnext_shard::{ControlHandle, ControlReply, ControlRequest, ControlResult, ControlStats};

/// 单次控制请求超时：管理面读路径必须短于 HTTP 超时（2s）。
const CONTROL_TIMEOUT: Duration = Duration::from_millis(1500);

pub struct RouterBackend {
    handles: Vec<ControlHandle>,
    shards: usize,
    /// 服务端抓包环（与 dtnext-net reactor 共享同一个 Arc）。
    capture: Arc<Capture>,
}

impl RouterBackend {
    pub fn new(handles: Vec<ControlHandle>, shards: usize, capture: Arc<Capture>) -> Self {
        Self {
            handles,
            shards: shards.max(1),
            capture,
        }
    }

    /// 与 dtnext-shard::shard_id_for 相同的分片选择规则（DefaultHasher 取模）。
    fn index(&self, uid: &str) -> usize {
        let mut hasher = DefaultHasher::new();
        uid.hash(&mut hasher);
        (hasher.finish() as usize) % self.shards
    }

    fn handle(&self, uid: &str) -> &ControlHandle {
        &self.handles[self.index(uid)]
    }
}

fn send(handle: &ControlHandle, req: ControlRequest) -> Result<(), BackendError> {
    handle
        .send(req)
        .map_err(|err| BackendError(format!("shard control send failed: {err}")))
}

async fn recv(
    rx: tokio::sync::oneshot::Receiver<ControlResult>,
) -> Result<ControlReply, BackendError> {
    match tokio::time::timeout(CONTROL_TIMEOUT, rx).await {
        Err(_) => Err(BackendError("shard control timeout".to_string())),
        Ok(Err(_)) => Err(BackendError("shard control channel closed".to_string())),
        Ok(Ok(Err(err))) => Err(BackendError(format!("shard control error: {err}"))),
        Ok(Ok(Ok(reply))) => Ok(reply),
    }
}

async fn stats(handle: &ControlHandle) -> Result<ControlStats, BackendError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send(handle, ControlRequest::Stats { reply: tx })?;
    match recv(rx).await? {
        ControlReply::Stats(stats) => Ok(stats),
        _ => Err(BackendError("unexpected stats reply".to_string())),
    }
}

async fn list_players(
    handle: &ControlHandle,
    limit: usize,
) -> Result<Vec<dtnext_shard::ControlPlayer>, BackendError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send(handle, ControlRequest::ListPlayers { limit, reply: tx })?;
    match recv(rx).await? {
        ControlReply::Players(players) => Ok(players),
        _ => Err(BackendError("unexpected players reply".to_string())),
    }
}

async fn player_meta(
    handle: &ControlHandle,
    uid: &str,
) -> Result<Option<dtnext_shard::ControlPlayerMeta>, BackendError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send(
        handle,
        ControlRequest::PlayerMeta {
            uid: uid.to_string(),
            reply: tx,
        },
    )?;
    match recv(rx).await? {
        ControlReply::PlayerMeta(meta) => Ok(meta),
        _ => Err(BackendError("unexpected meta reply".to_string())),
    }
}

async fn read_partition(
    handle: &ControlHandle,
    uid: &str,
    key: &str,
) -> Result<Option<Vec<u8>>, BackendError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    send(
        handle,
        ControlRequest::ReadPartition {
            uid: uid.to_string(),
            key: key.to_string(),
            reply: tx,
        },
    )?;
    match recv(rx).await? {
        ControlReply::Partition(bytes) => Ok(bytes),
        _ => Err(BackendError("unexpected partition reply".to_string())),
    }
}

fn capture_entry(record: CaptureRecord) -> CaptureEntry {
    CaptureEntry {
        seq: record.seq,
        source: record.source,
        at_ms: record.at_ms,
        method: record.method,
        path: record.path,
        query: record.query,
        status: record.status,
        duration_ms: record.duration_ms,
        uid: record.uid,
        user_agent: record.user_agent,
        req_bytes: record.req_bytes,
        resp_bytes: record.resp_bytes,
        req_body: record.req_body,
        resp_body: record.resp_body,
        req_truncated: record.req_truncated,
        resp_truncated: record.resp_truncated,
        note: record.note,
    }
}

#[allow(async_fn_in_trait)]
impl Backend for RouterBackend {
    async fn shard_count(&self) -> usize {
        self.shards
    }

    async fn shard_stats(&self) -> Vec<ShardStat> {
        let mut out = Vec::with_capacity(self.handles.len());
        for handle in &self.handles {
            match stats(handle).await {
                Ok(s) => out.push(ShardStat {
                    id: handle.id,
                    players: s.players,
                    store_ok: s.store_ok,
                    wal_bytes: s.wal_bytes,
                }),
                Err(err) => {
                    tracing::warn!(shard = handle.id, error = %err, "admin shard stats failed");
                    out.push(ShardStat {
                        id: handle.id,
                        players: 0,
                        store_ok: false,
                        wal_bytes: 0,
                    });
                }
            }
        }
        out
    }

    async fn list_players(&self, limit: usize) -> Vec<PlayerListEntry> {
        let mut out = Vec::new();
        for handle in &self.handles {
            if out.len() >= limit {
                break;
            }
            match list_players(handle, limit - out.len()).await {
                Ok(players) => {
                    for player in players {
                        out.push(PlayerListEntry {
                            uid: player.uid,
                            shard: handle.id,
                        });
                    }
                }
                Err(err) => {
                    tracing::warn!(shard = handle.id, error = %err, "admin list players failed")
                }
            }
        }
        out
    }

    async fn player_meta(&self, uid: &str) -> Result<Option<PlayerMeta>, BackendError> {
        let handle = self.handle(uid);
        Ok(player_meta(handle, uid).await?.map(|meta| PlayerMeta {
            uid: meta.uid,
            shard: handle.id,
            version: meta.version,
            partitions: meta.partitions,
        }))
    }

    async fn read_partition(&self, uid: &str, key: &str) -> Result<Option<Vec<u8>>, BackendError> {
        let handle = self.handle(uid);
        read_partition(handle, uid, key).await
    }

    async fn capture_list(&self, query: CaptureQuery) -> (Vec<CaptureEntry>, CaptureStats) {
        let filter = dtnext_net::capture::CaptureFilter {
            limit: query.limit,
            offset: query.offset,
            method: query.method,
            text: query.text,
            status_class: query.status_class,
            since_seq: query.since_seq,
            source: query.source,
        };
        let items = self
            .capture
            .list(&filter)
            .into_iter()
            .map(capture_entry)
            .collect();
        let stats = self.capture.stats();
        (
            items,
            CaptureStats {
                capacity: stats.capacity,
                stored: stats.stored,
                dropped: stats.dropped,
                last_seq: stats.last_seq,
            },
        )
    }

    async fn capture_get(&self, seq: u64) -> Option<CaptureEntry> {
        self.capture.get(seq).map(capture_entry)
    }

    async fn capture_clear(&self) -> usize {
        self.capture.clear()
    }

    async fn capture_ingest(&self, batch: CaptureIngest) -> usize {
        let fallback = if batch.source.trim().is_empty() {
            "external".to_string()
        } else {
            batch.source
        };
        let items = batch
            .items
            .into_iter()
            .map(|item| ingest_item(item, &fallback))
            .collect();
        self.capture.ingest(items)
    }
}

fn ingest_item(item: CaptureIngestItem, fallback_source: &str) -> IngestItem {
    let source = if item.source.trim().is_empty() {
        fallback_source.to_string()
    } else {
        item.source
    };
    IngestItem {
        source,
        at_ms: item.at_ms,
        method: item.method,
        path: item.path,
        query: item.query,
        status: item.status,
        duration_ms: item.duration_ms,
        uid: item.uid,
        user_agent: item.user_agent,
        req_body: item.req_body.map(String::into_bytes),
        resp_body: item.resp_body.map(String::into_bytes),
        note: item.note,
    }
}
