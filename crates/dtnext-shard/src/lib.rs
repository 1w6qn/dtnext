//! 分片运行时（M1：多玩家）。
//!
//! 设计见 docs/design.md §3：
//! - 每分片一个 OS 线程，独占本片玩家状态与日志，分片内无锁；
//! - reactor 解析请求后按 uid 哈希投递，请求携带 uid，分片在本地 map 中取/建玩家；
//! - 玩家状态按需从种子模板独立加载（不同玩家互不共享可变状态）；
//! - 重响应（1.3MB 编码 + gzip）在分片线程完成，reactor 只做 IO。
//!
//! M1 尚未完成的部分：类型化状态、日志重放/快照、淘汰后续存。

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;

use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_data::Package;
use dtnext_rules::RuleError;
use dtnext_state::PlayerState;
use tokio::sync::oneshot;

/// 每分片常驻玩家上限；超出按 LRU 淘汰（M1 尚无快照，淘汰即丢弃状态，仅作内存保护）。
pub const DEFAULT_MAX_PLAYERS_PER_SHARD: usize = 512;

/// 玩家初始状态来源：每个玩家独立加载，分片内不共享可变状态。
#[derive(Clone)]
pub enum PlayerSeed {
    /// 无存档时使用的最小状态。
    Minimal,
    /// 存档 JSON 模板（user 全量对象）；每个玩家解析一次，保证互相独立。
    Json(Arc<Vec<u8>>),
}

impl PlayerSeed {
    /// 加载一个全新的玩家状态。
    pub fn load(&self) -> Result<PlayerState> {
        match self {
            PlayerSeed::Minimal => Ok(PlayerState::default_minimal()),
            PlayerSeed::Json(bytes) => PlayerState::from_save_json(bytes),
        }
    }
}

/// 分片运行时选项。
pub struct ShardOptions {
    /// 命令日志目录；None 表示不写日志。
    pub log_dir: Option<PathBuf>,
    /// 共享只读内容包（mmap + schema，Arc 计数）。
    pub package: Option<Arc<Package>>,
    /// 每分片常驻玩家上限。
    pub max_players_per_shard: usize,
}

impl Default for ShardOptions {
    fn default() -> Self {
        Self {
            log_dir: None,
            package: None,
            max_players_per_shard: DEFAULT_MAX_PLAYERS_PER_SHARD,
        }
    }
}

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

/// 分片请求的统一结果类型。
pub type ShardResult = std::result::Result<ShardReply, ShardError>;

impl ShardError {
    pub fn unavailable(msg: impl Into<String>) -> Self {
        let msg = msg.into();
        let body = serde_json::json!({ "status": 503, "msg": msg });
        Self {
            status: 503,
            body: Bytes::from(serde_json::to_vec(&body).unwrap_or_default()),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        let msg = msg.into();
        let body = serde_json::json!({ "status": 500, "msg": msg });
        Self {
            status: 500,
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

/// anyhow 错误（玩家状态加载失败等）→ 500 响应。
fn anyhow_to_shard(err: anyhow::Error) -> ShardError {
    ShardError::internal(err.to_string())
}

/// 分片命令（M1：账号同步类 + 模块 #1）。
pub enum ShardRequest {
    SyncData {
        uid: String,
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncStatus {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncPushMessage {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #1：使用物品（真实变更 → delta → 缓存失效全链路）。
    UseItem {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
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
    /// 启动 N 个分片；每个分片维护自己的玩家 map，玩家首次访问时从种子加载。
    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let shards = shards.max(1);
        // 启动前验证种子可加载，避免运行期才暴露坏存档。
        seed.load().context("validate player seed")?;
        let mut handles = Vec::with_capacity(shards);
        for id in 0..shards {
            let (tx, rx) = sync_channel(1024);
            let seed = seed.clone();
            let log_dir = options.log_dir.clone();
            let package = options.package.clone();
            let max_players = options.max_players_per_shard.max(1);
            std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || run_shard(id, seed, rx, log_dir, package, max_players))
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
    seed: PlayerSeed,
    rx: Receiver<ShardRequest>,
    log_dir: Option<PathBuf>,
    package: Option<Arc<Package>>,
    max_players: usize,
) {
    let mut worker = ShardWorker::new(seed, package, max_players);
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
                uid,
                ts,
                accept_gzip,
                reply,
            } => {
                // 先写 WAL 再改状态：同步会把 pushFlags.status 置为 ts，恢复时按序重放。
                if let Some(log) = log.as_mut() {
                    if let Err(err) = log.append(OP_SYNC_DATA, ts, &uid, &[]) {
                        tracing::warn!(shard = id, error = %err, "append shard command log failed");
                    }
                }
                let out = worker
                    .player_mut(&uid)
                    .map(|player| player.sync_data_response(ts, accept_gzip))
                    .map_err(anyhow_to_shard);
                let _ = reply.send(out);
            }
            ShardRequest::SyncStatus { uid, ts, reply } => {
                let out = worker
                    .player_mut(&uid)
                    .map(|player| player.sync_status_reply(ts))
                    .map_err(anyhow_to_shard);
                let _ = reply.send(out);
            }
            ShardRequest::SyncPushMessage { uid, ts, reply } => {
                let out = worker
                    .player_mut(&uid)
                    .map(|player| player.sync_push_message_reply(ts))
                    .map_err(anyhow_to_shard);
                let _ = reply.send(out);
            }
            ShardRequest::UseItem {
                uid,
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                // WAL 记录完整请求（含 now），重放时按同一顺序重执行规则即可复现状态。
                if let Some(log) = log.as_mut() {
                    let payload = serde_json::json!({
                        "itemId": &item_id,
                        "instId": &inst_id,
                        "count": count,
                    });
                    let payload = serde_json::to_vec(&payload).unwrap_or_default();
                    if let Err(err) = log.append(OP_USE_ITEM, now, &uid, &payload) {
                        tracing::warn!(shard = id, error = %err, "append shard command log failed");
                    }
                }
                let out = worker
                    .player_mut(&uid)
                    .map_err(anyhow_to_shard)
                    .and_then(|player| player.use_item_response(now, &item_id, inst_id.as_deref(), count));
                let _ = reply.send(out);
            }
        }
    }
}

/// 一个分片执行线程：玩家 map + 种子 + 内容包。
struct ShardWorker {
    seed: PlayerSeed,
    package: Option<Arc<Package>>,
    max_players: usize,
    players: HashMap<String, PlayerWorker>,
    /// 单调递增的访问序号，用于 LRU 淘汰。
    access_seq: u64,
}

impl ShardWorker {
    fn new(seed: PlayerSeed, package: Option<Arc<Package>>, max_players: usize) -> Self {
        Self {
            seed,
            package,
            max_players,
            players: HashMap::new(),
            access_seq: 0,
        }
    }

    /// 取玩家；不存在则按种子加载一个新状态。
    fn player_mut(&mut self, uid: &str) -> Result<&mut PlayerWorker> {
        self.access_seq += 1;
        let seq = self.access_seq;
        if !self.players.contains_key(uid) {
            if self.players.len() >= self.max_players {
                self.evict_lru();
            }
            let player = self
                .seed
                .load()
                .with_context(|| format!("load player state for uid {uid}"))?;
            self.players.insert(
                uid.to_owned(),
                PlayerWorker::new(player, self.package.clone()),
            );
        }
        let player = self.players.get_mut(uid).expect("player entry was just ensured");
        player.last_used = seq;
        Ok(player)
    }

    fn evict_lru(&mut self) {
        let victim = self
            .players
            .iter()
            .min_by_key(|(_, player)| player.last_used)
            .map(|(uid, _)| uid.clone());
        if let Some(uid) = victim {
            self.players.remove(&uid);
            tracing::warn!(
                uid = %uid,
                players = self.players.len(),
                "evict player state (M1 durability not implemented yet)"
            );
        }
    }

    #[cfg(test)]
    fn player_count(&self) -> usize {
        self.players.len()
    }
}

/// 单玩家工作区。
struct PlayerWorker {
    player: PlayerState,
    /// 共享只读内容包（mmap + schema）；分片内解码记录零拷贝。
    package: Option<Arc<Package>>,
    cache: Option<BodyCache>,
    /// 最近一次访问序号（LRU）。
    last_used: u64,
}

/// 全量 syncData 响应字节缓存：同 (ts, version) 直接复用，避免重复拼接与 gzip。
struct BodyCache {
    ts: i64,
    version: u64,
    identity: Bytes,
    gzip: Option<Bytes>,
}

impl PlayerWorker {
    fn new(player: PlayerState, package: Option<Arc<Package>>) -> Self {
        Self {
            player,
            package,
            cache: None,
            last_used: 0,
        }
    }

    fn sync_data_response(&mut self, ts: i64, accept_gzip: bool) -> ShardReply {
        if let Err(err) = self.player.set_push_flags_status(ts) {
            tracing::warn!(error = %err, "set pushFlags.status failed");
        }
        let version = self.player.version();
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
        let user = self.player.user_bytes();
        let ts_text = ts.to_string();
        let mut body = Vec::with_capacity(user.len() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts_text.as_bytes());
        body.extend_from_slice(b",\"user\":");
        body.extend_from_slice(user);
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        // 全量状态已下发，脏位清空（后续 syncStatus 只报新改动）
        self.player.clear_dirty();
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

    fn sync_status_reply(&mut self, ts: i64) -> ShardReply {
        let mut body = format!(r#"{{"ts":{},"result":{{}},"#, ts);
        body.push_str(&self.take_delta_inner());
        body.push('}');
        ShardReply {
            bytes: Bytes::from(body.into_bytes()),
            gzip: false,
        }
    }

    fn sync_push_message_reply(&mut self, ts: i64) -> ShardReply {
        let mut body = format!(r#"{{"now":{},"next":{},"#, ts, ts + 60);
        body.push_str(&self.take_delta_inner());
        body.push('}');
        ShardReply {
            bytes: Bytes::from(body.into_bytes()),
            gzip: false,
        }
    }

    /// 模块 #1：使用物品 → 校验/扣减/发放，响应带 items + 本次 delta。
    fn use_item_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
        let req = dtnext_rules::UseItemRequest {
            item_id: item_id.to_string(),
            inst_id: inst_id.map(str::to_string),
            count,
        };
        let outcome = dtnext_rules::use_item(&package, &mut self.player, now, &req)?;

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
        match self.player.take_delta_json() {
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

const LOG_MAGIC: &[u8; 4] = b"DTL2";
const OP_SYNC_DATA: u16 = 1;
const OP_USE_ITEM: u16 = 2;

/// 分片命令日志（M1 骨架：append + flush，记录 uid 与完整请求，供重放）。
///
/// 记录格式：magic(4) | seq(u64) | ts(i64) | uid_len(u16) | uid | op(u16) | payload_len(u32) | crc(u32) | payload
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

    fn append(&mut self, op: u16, ts: i64, uid: &str, payload: &[u8]) -> Result<()> {
        let uid_bytes = uid.as_bytes();
        let mut record = Vec::with_capacity(4 + 8 + 8 + 2 + uid_bytes.len() + 2 + 4 + 4 + payload.len());
        record.extend_from_slice(LOG_MAGIC);
        record.extend_from_slice(&self.seq.to_le_bytes());
        record.extend_from_slice(&(ts as u64).to_le_bytes());
        record.extend_from_slice(&(uid_bytes.len() as u16).to_le_bytes());
        record.extend_from_slice(uid_bytes);
        record.extend_from_slice(&op.to_le_bytes());
        record.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        let crc = crc32fast::hash(payload);
        record.extend_from_slice(&crc.to_le_bytes());
        record.extend_from_slice(payload);
        self.file.write_all(&record)?;
        self.file.flush()?;
        self.seq += 1;
        Ok(())
    }
}
