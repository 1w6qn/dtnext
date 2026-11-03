//! 分片运行时（M0 骨架）。
//!
//! 设计见 docs/design.md §3：
//! - 每分片一个 OS 线程，独占玩家状态与日志，分片内无锁；
//! - reactor 解析请求后按 uid 哈希投递，分片同步执行并回传响应字节（Bytes 所有权移交）；
//! - 当前 M0 只有账号同步类命令，player 只存在于 uid 所属分片。
//!
//! 与旧实现的差别：不再共享一个执行线程；重响应（1.3MB 编码 + gzip）在分片线程完成，
//! reactor 只做 IO。

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};

use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_data::Package;
use dtnext_rules::RuleError;
use dtnext_state::PlayerState;
use std::sync::Arc;
use tokio::sync::oneshot;

/// 分片回传的响应。
#[derive(Debug, Clone)]
pub struct ShardReply {
    pub bytes: Bytes,
    pub gzip: bool,
}

/// 分片回传的业务错误（已带 HTTP 状态码与响应体，reactor 直接写回）。
#[derive(Debug, Clone)]
pub struct ShardError {
    pub status: u16,
    pub body: Bytes,
}

impl ShardError {
    pub fn unavailable(msg: impl Into<String>) -> Self {
        let msg = msg.into();
        let body = serde_json::json!({ "status": 503, "msg": msg });
        Self {
            status: 503,
            body: Bytes::from(serde_json::to_vec(&body).unwrap_or_default()),
        }
    }
}

impl From<RuleError> for ShardError {
    fn from(err: RuleError) -> Self {
        Self {
            status: err.status(),
            body: Bytes::from(err.to_body()),
        }
    }
}

/// 分片命令（M0：账号同步类）。
pub enum ShardRequest {
    SyncData {
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardReply>,
    },
    SyncStatus {
        ts: i64,
        reply: oneshot::Sender<ShardReply>,
    },
    SyncPushMessage {
        ts: i64,
        reply: oneshot::Sender<ShardReply>,
    },
    /// 模块 #1：使用物品（真实变更 → delta → 缓存失效全链路）。
    UseItem {
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<std::result::Result<ShardReply, ShardError>>,
    },
}

pub struct ShardHandle {
    pub id: usize,
    tx: SyncSender<ShardRequest>,
}

impl ShardHandle {
    pub fn send(&self, req: ShardRequest) -> Result<()> {
        self.tx
            .send(req)
            .map_err(|_| anyhow::anyhow!("shard {} is gone", self.id))
    }
}

/// 分片路由表（uid → 分片）。
pub struct ShardRouter {
    handles: Vec<ShardHandle>,
    shards: usize,
}

impl ShardRouter {
    /// 启动 N 个分片；owner_uid 的玩家状态放在它所属的分片上，其它分片为空。
    ///
    /// package 是所有分片共享的只读内容包（mmap，Arc 计数）。
    pub fn spawn(
        shards: usize,
        owner_uid: &str,
        player: PlayerState,
        log_dir: Option<PathBuf>,
        package: Option<Arc<Package>>,
    ) -> Result<Self> {
        let shards = shards.max(1);
        let owner_shard = shard_id_for(owner_uid, shards);
        let mut handles = Vec::with_capacity(shards);
        let mut owner_player = Some(player);
        for id in 0..shards {
            let (tx, rx) = sync_channel(1024);
            let player = if id == owner_shard {
                owner_player.take()
            } else {
                None
            };
            let dir = log_dir.clone();
            let package = package.clone();
            std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || run_shard(id, player, rx, dir, package))
                .with_context(|| format!("spawn shard {id}"))?;
            handles.push(ShardHandle { id, tx });
        }
        Ok(Self { handles, shards })
    }

    pub fn len(&self) -> usize {
        self.shards
    }

    pub fn is_empty(&self) -> bool {
        self.shards == 0
    }

    /// 按 uid 选分片。
    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        &self.handles[shard_id_for(uid, self.shards)]
    }
}

fn shard_id_for(uid: &str, shards: usize) -> usize {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    (hasher.finish() as usize) % shards
}

fn run_shard(
    id: usize,
    player: Option<PlayerState>,
    rx: Receiver<ShardRequest>,
    log_dir: Option<PathBuf>,
    package: Option<Arc<Package>>,
) {
    let mut worker = PlayerWorker::new(player, package);
    let mut log = match log_dir {
        Some(dir) => match ShardLog::open(&dir, id) {
            Ok(log) => Some(log),
            Err(err) => {
                tracing::warn!(shard = id, error = %err, "open shard log failed");
                None
            }
        },
        None => None,
    };
    while let Ok(req) = rx.recv() {
        match req {
            ShardRequest::SyncData {
                ts,
                accept_gzip,
                reply,
            } => {
                if let Some(log) = log.as_mut() {
                    if let Err(err) = log.append(OP_SYNC_DATA, ts, &[]) {
                        tracing::warn!(shard = id, error = %err, "append shard command log failed");
                    }
                }
                let out = worker.sync_data_response(ts, accept_gzip);
                let _ = reply.send(out);
            }
            ShardRequest::SyncStatus { ts, reply } => {
                let _ = reply.send(ShardReply {
                    bytes: Bytes::from(worker.sync_status_body(ts).into_bytes()),
                    gzip: false,
                });
            }
            ShardRequest::SyncPushMessage { ts, reply } => {
                let _ = reply.send(ShardReply {
                    bytes: Bytes::from(worker.sync_push_message_body(ts).into_bytes()),
                    gzip: false,
                });
            }
            ShardRequest::UseItem {
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                if let Some(log) = log.as_mut() {
                    // 载荷带上 itemId，回放时能精确重放命令
                    if let Err(err) = log.append(OP_USE_ITEM, now, item_id.as_bytes()) {
                        tracing::warn!(shard = id, error = %err, "append shard command log failed");
                    }
                }
                let out = worker.use_item_response(now, &item_id, inst_id.as_deref(), count);
                let _ = reply.send(out);
            }
        }
    }
}

/// 单玩家工作区（M1 由状态生成器替换 PlayerState）。
struct PlayerWorker {
    player: Option<PlayerState>,
    /// 共享只读内容包（mmap + schema）；分片内解码记录零拷贝。
    package: Option<Arc<Package>>,
    cache: Option<BodyCache>,
}

/// 全量 syncData 响应字节缓存：同 (ts, version) 直接复用，避免重复拼接与 gzip。
struct BodyCache {
    ts: i64,
    version: u64,
    identity: Bytes,
    gzip: Option<Bytes>,
}

const EMPTY_SYNC_DATA: &[u8] =
    b"{\"result\":0,\"ts\":0,\"user\":{},\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}";

impl PlayerWorker {
    fn new(player: Option<PlayerState>, package: Option<Arc<Package>>) -> Self {
        Self {
            player,
            package,
            cache: None,
        }
    }

    fn sync_data_response(&mut self, ts: i64, accept_gzip: bool) -> ShardReply {
        let Some(player) = self.player.as_mut() else {
            return ShardReply {
                bytes: Bytes::from_static(EMPTY_SYNC_DATA),
                gzip: false,
            };
        };
        if let Err(err) = player.set_push_flags_status(ts) {
            tracing::warn!(error = %err, "set pushFlags.status failed");
        }
        let version = player.version();
        if let Some(cache) = &self.cache {
            if cache.ts == ts && cache.version == version {
                if accept_gzip {
                    if let Some(gz) = &cache.gzip {
                        return ShardReply {
                            bytes: gz.clone(),
                            gzip: true,
                        };
                    }
                } else {
                    return ShardReply {
                        bytes: cache.identity.clone(),
                        gzip: false,
                    };
                }
            }
        }
        // 全量装配：prefix + 分区字节 + suffix（一次分配，无 Value 遍历）
        let user = player.user_bytes();
        let ts_text = ts.to_string();
        let mut body = Vec::with_capacity(user.len() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts_text.as_bytes());
        body.extend_from_slice(b",\"user\":");
        body.extend_from_slice(user);
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        // 全量状态已下发，脏位清空（后续 syncStatus 只报新改动）
        player.clear_dirty();
        let identity = Bytes::from(body);
        let gzip = if accept_gzip {
            gzip_compress(&identity).ok().map(Bytes::from)
        } else {
            None
        };
        let reply = match &gzip {
            Some(gz) => ShardReply {
                bytes: gz.clone(),
                gzip: true,
            },
            None => ShardReply {
                bytes: identity.clone(),
                gzip: false,
            },
        };
        self.cache = Some(BodyCache {
            ts,
            version,
            identity,
            gzip,
        });
        reply
    }

    fn sync_status_body(&mut self, ts: i64) -> String {
        let mut body = format!(r#"{{"ts":{},"result":{{}},"#, ts);
        body.push_str(&self.take_delta_inner());
        body.push('}');
        body
    }

    fn sync_push_message_body(&mut self, ts: i64) -> String {
        let mut body = format!(r#"{{"now":{},"next":{},"#, ts, ts + 60);
        body.push_str(&self.take_delta_inner());
        body.push('}');
        body
    }

    /// 模块 #1：使用物品 → 校验/扣减/发放，响应带 items + 本次 delta。
    fn use_item_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> std::result::Result<ShardReply, ShardError> {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
        let req = dtnext_rules::UseItemRequest {
            item_id: item_id.to_string(),
            inst_id: inst_id.map(str::to_string),
            count,
        };
        let outcome = {
            let player = self
                .player
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("玩家状态不存在"))?;
            dtnext_rules::use_item(&package, player, now, &req)?
        };

        // 响应形状对齐旧实现：{items:[ItemBundle...], playerDataDelta:{modified,deleted}}
        let mut body = String::with_capacity(96 + outcome.items.len() * 48);
        body.push_str("{\"items\":[");
        for (i, item) in outcome.items.iter().enumerate() {
            if i > 0 {
                body.push(',');
            }
            body.push_str(&item.to_json().to_string());
        }
        body.push_str("],");
        body.push_str(&self.take_delta_inner());
        body.push('}');
        Ok(ShardReply {
            bytes: Bytes::from(body.into_bytes()),
            gzip: false,
        })
    }

    /// 取出 delta 的内层（去掉最外层大括号）；无脏分区时给空增量。
    fn take_delta_inner(&mut self) -> String {
        match self.player.as_mut().and_then(PlayerState::take_delta_json) {
            Some(json) => json[1..json.len() - 1].to_string(),
            None => r#""playerDataDelta":{"modified":{},"deleted":{}}"#.to_string(),
        }
    }
}

fn gzip_compress(input: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(
        Vec::with_capacity(input.len() / 8 + 32),
        flate2::Compression::fast(),
    );
    encoder.write_all(input)?;
    Ok(encoder.finish()?)
}

const LOG_MAGIC: &[u8; 4] = b"DTL1";
const OP_SYNC_DATA: u16 = 1;
const OP_USE_ITEM: u16 = 2;

/// 分片命令日志（M0 骨架：append + flush；group commit/快照在 M1）。
struct ShardLog {
    file: std::fs::File,
    seq: u64,
}

impl ShardLog {
    fn open(dir: &std::path::Path, shard_id: usize) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("create log dir {}", dir.display()))?;
        let path = dir.join(format!("shard-{shard_id}.log"));
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open log {}", path.display()))?;
        Ok(Self { file, seq: 0 })
    }

    fn append(&mut self, op: u16, ts: i64, extra: &[u8]) -> Result<()> {
        let payload: Vec<u8> = {
            let mut v = Vec::with_capacity(10 + extra.len());
            v.extend_from_slice(&op.to_le_bytes());
            v.extend_from_slice(&ts.to_le_bytes());
            v.extend_from_slice(extra);
            v
        };
        let mut record = Vec::with_capacity(4 + 4 + 8 + 8 + 4 + payload.len());
        record.extend_from_slice(LOG_MAGIC);
        record.extend_from_slice(&(self.seq).to_le_bytes());
        record.extend_from_slice(&(ts as u64).to_le_bytes());
        record.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        let crc = crc32fast::hash(&payload);
        record.extend_from_slice(&crc.to_le_bytes());
        record.extend_from_slice(&payload);
        self.file.write_all(&record)?;
        self.file.flush()?;
        self.seq += 1;
        Ok(())
    }
}