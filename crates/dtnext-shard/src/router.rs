//! 分片路由表、发送句柄与管理控制通道。

use super::resources::{ShardResources, ShardSettings};
use crate::execution::PlayerTask;
use super::runtime::run_shard;
use super::storage::PreparedStore;
use super::*;
use tokio::sync::mpsc;

mod layout;

pub(super) fn check_owner(uid: &str, id: usize, shards: usize) -> Result<()> {
    let expected = shard_id_for(uid, shards);
    anyhow::ensure!(id == expected,
        "player in shard-{id} routes to shard-{expected} with {shards} shards; verify the original layout and restore a consistent backup");
    Ok(())
}

pub struct ShardHandle {
    pub id: usize,
    tx: mpsc::Sender<ShardMessage>,
}

pub(super) enum ShardMessage {
    Player(PlayerTask),
    Shutdown,
}

#[derive(Debug)]
pub enum ShardDispatchError {
    Full,
    Closed,
    ReplyLost,
}

impl std::fmt::Display for ShardDispatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "shard queue is full",
            Self::Closed => "shard queue is closed",
            Self::ReplyLost => "shard closed its reply after accepting the request",
        })
    }
}

impl std::error::Error for ShardDispatchError {}

impl ShardHandle {
    pub async fn enqueue_operation<C: PlayerOperation>(
        &self, uid: &str, now: i64, command: C,
    ) -> Result<oneshot::Receiver<ShardResult<C::Output>>, ShardDispatchError> {
        let (reply, response) = oneshot::channel();
        let task = command.into_task(uid.to_owned(), now, reply);
        self.tx.send(ShardMessage::Player(task)).await.map_err(|_| ShardDispatchError::Closed)?;
        Ok(response)
    }

    pub async fn execute<C: PlayerOperation>(
        &self, uid: &str, now: i64, command: C,
    ) -> Result<ShardResult<C::Output>, ShardDispatchError> {
        let response = self.enqueue_operation(uid, now, command).await?;
        response.await.map_err(|_| ShardDispatchError::ReplyLost)
    }

    /// 满队列立即拒绝。只有 ReplyLost 表示分片已接收，业务可能已经提交。
    pub async fn try_execute<C: PlayerOperation>(
        &self, uid: &str, now: i64, command: C,
    ) -> Result<ShardResult<C::Output>, ShardDispatchError> {
        self.try_dispatch(|reply| command.into_task(uid.to_owned(), now, reply)).await
    }

    pub(crate) async fn try_dispatch<T>(
        &self, task: impl FnOnce(oneshot::Sender<ShardResult<T>>) -> PlayerTask,
    ) -> Result<ShardResult<T>, ShardDispatchError> {
        let (reply, response) = oneshot::channel();
        self.tx.try_send(ShardMessage::Player(task(reply))).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => ShardDispatchError::Full,
            mpsc::error::TrySendError::Closed(_) => ShardDispatchError::Closed,
        })?;
        response.await.map_err(|_| ShardDispatchError::ReplyLost)
    }
}

// ---------------------------------------------------------------------------
// 管理面控制通道（见 docs/gui-design.md）
//
// 每条分片除玩家请求通道外，另有一条小深度的有界控制队列。管理线程不持有玩家
// 状态指针，只把 ControlRequest 投进来，由分片线程在玩家请求的空隙里执行。
// ---------------------------------------------------------------------------

/// 管理面命令入口。
pub enum ControlRequest {
    /// 分片概要：玩家数、容量、持久化状态与 WAL 字节数。
    Stats {
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 列出当前驻留内存的玩家 uid；不会为了列表去物化新玩家。
    ListPlayers {
        prefix: String,
        limit: usize,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 单个玩家的版本号与分区键（Phase 1 允许按需物化）。
    PlayerMeta {
        uid: String,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 读单个分区的完整 JSON 字节（上限 1 MiB）。
    ReadPartition {
        uid: String,
        key: String,
        /// Only supplied for business-time player projections by the authenticated read handler.
        now: Option<i64>,
        trace: Option<(String, std::time::Instant)>,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    StrongholdAdmin {
        now: i64,
        command: dtnext_ops::stronghold::Command,
        reply: oneshot::Sender<dtnext_ops::stronghold::Result>,
    },
    StrongholdSave {
        uid: String,
        now: i64,
        phase_now: i64,
        edit: Option<dtnext_ops::stronghold::SaveEdit>,
        request_id: String,
        reply: oneshot::Sender<dtnext_ops::stronghold::SaveResult>,
    },
    OperatorGold {
        uid: String,
        edit: dtnext_ops::gold::GoldEdit,
        request_id: String,
        reply: oneshot::Sender<dtnext_ops::gold::GoldResult>,
    },
    ReadReplay {
        uid: String,
        stage_id: String,
        reply: oneshot::Sender<ControlResult>,
    },
    EditSquad {
        uid: String,
        now: i64,
        squad_id: i64,
        edit: dtnext_ops::squad::EditSquad,
        reply: oneshot::Sender<dtnext_ops::squad::EditResult>,
    },
    EditBuildingRoom {
        uid: String,
        now: i64,
        edit: dtnext_ops::building_room::EditRoom,
        reply: oneshot::Sender<dtnext_ops::building_room::EditResult>,
    },
    BuildingFastForward {
        uid: String,
        now: i64,
        edit: dtnext_ops::building::FastForward,
        reply: oneshot::Sender<dtnext_ops::building::FastForwardResult>,
    },
    OperatorBackup {
        uid: String,
        now: i64,
        operation: dtnext_ops::backup::BackupOperation,
        request_id: String,
        reply: oneshot::Sender<dtnext_ops::backup::BackupResult>,
    },
    OperatorMail {
        uid: String,
        now: i64,
        operation: dtnext_ops::mail::MailOperation,
        request_id: String,
        reply: oneshot::Sender<dtnext_ops::mail::MailResult>,
    },
    ImportSave {
        uid: String,
        body: Bytes,
        mode: SaveImportMode,
        reply: oneshot::Sender<std::result::Result<SaveImport, SaveImportError>>,
    },
    // Startup opt-in only: no HTTP or operator request maps to this command.
    PrepareManagedBaseOfficeMeeting {
        uid: String,
        now: i64,
        expected_storage_sha256: [u8; 32],
        expected_content_hash: String,
        office_slot: Option<String>,
        reply: oneshot::Sender<anyhow::Result<bool>>,
    },
    /// Startup-only full-base operation for an explicitly approved local slot.
    PrepareManagedFullBase {
        uid: String,
        now: i64,
        expected_storage_sha256: [u8; 32],
        expected_content_hash: String,
        mark_local_sandbox: bool,
        reply: oneshot::Sender<anyhow::Result<bool>>,
    },
    PrepareVersionTestSave {
        uid: String,
        now: i64,
        reply: oneshot::Sender<anyhow::Result<bool>>,
    },
    /// 健康探针：确认分片线程仍在转。
    Ping {
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
}

/// 管理面读命令的成功回包。
pub enum ControlReply {
    Pong,
    Stats(ControlStats),
    Players { uids: Vec<String>, total: usize },
    PlayerMeta(Option<ControlPlayerMeta>),
    Partition(Option<Vec<u8>>),
    TimedPartition {
        bytes: Option<Vec<u8>>,
        timing: dtnext_ops::read_timing::PartitionTiming,
    },
    Replay(Option<String>),
}

/// 控制命令结果（错误只回给管理面，不影响分片）。
pub type ControlResult = std::result::Result<ControlReply, ControlError>;

/// 分片概要快照（按控制命令执行时点取值）。
#[derive(Debug, Clone)]
pub struct ControlStats {
    pub players: usize,
    pub max_players: usize,
    pub store_ok: bool,
    pub wal_bytes: u64,
    pub log_dir: Option<String>,
}

/// 玩家元信息：状态版本 + 分区键（不含分区内容）。
#[derive(Debug, Clone)]
pub struct ControlPlayerMeta {
    pub uid: String,
    pub version: u64,
    pub partitions: Vec<String>,
}

/// 控制命令错误：管理面据此区分 4xx（参数非法）与 5xx（分片内部失败）。
#[derive(Debug, Clone)]
pub struct ControlError {
    message: String,
}

impl ControlError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ControlError {}

/// 单个分片的控制通道句柄（克隆安全，可跨管理面线程持有）。
#[derive(Clone)]
pub struct ControlHandle {
    pub id: usize,
    tx: mpsc::Sender<ControlRequest>,
}

impl ControlHandle {
    pub async fn send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.tx
            .send(req)
            .await
            .map_err(|_| format!("shard {} control channel is gone", self.id))
    }

    /// 大请求在队列满时立即失败，避免堵住管理线程。
    pub fn try_send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.tx.try_send(req).map_err(|err| err.to_string())
    }
}

/// 管理面控制通道集合；封装 UID 到控制句柄的分片路由。
#[derive(Clone)]
pub struct ControlRouter {
    handles: Vec<ControlHandle>,
}

impl ControlRouter {
    pub fn len(&self) -> usize {
        self.handles.len()
    }

    pub fn handle_at(&self, id: usize) -> Option<&ControlHandle> {
        self.handles.get(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ControlHandle> {
        self.handles.iter()
    }

    pub fn handle_for(&self, uid: &str) -> &ControlHandle {
        &self.handles[shard_id_for(uid, self.handles.len())]
    }
}

/// 分片路由表（uid → 分片）。
pub struct ShardRouter {
    handles: Vec<ShardHandle>,
    /// 每条分片的管理面控制通道（与玩家请求通道彼此独立）。
    controls: Vec<ControlHandle>,
    social_directory: Arc<SocialDirectory>,
    team_quest_ids: std::collections::BTreeSet<String>,
    multiplay_v3_ids: std::collections::BTreeSet<String>,
    joins: Mutex<Vec<JoinHandle<Result<()>>>>,
}

impl ShardRouter {
    /// 在启动配置库等可写服务之前核对分片数量。0 表示优先使用初次建库时固定的布局。
    pub fn resolve_shards(root: Option<&std::path::Path>, configured: usize) -> Result<usize> {
        Ok(layout::Layout::inspect(root, configured)?.count)
    }

    /// 启动 N 个分片；每个分片维护自己的玩家 map 与持久化目录。
    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let requested = if options.log_dir.is_none() { shards.max(1) } else { shards };
        let layout = layout::Layout::inspect(options.log_dir.as_deref(), requested)?;
        let shards = layout.count;
        // 启动前验证种子可加载，避免运行期才暴露坏存档。
        seed.load().context("validate player seed")?;
        // 先检查所有分片，避免旧档被当成空档或因降级而进入无持久化模式。
        if let Some(root) = options.log_dir.as_deref() {
            for id in 0..shards {
                let shard_dir = root.join(format!("shard-{id}"));
                ShardStore::validate_database(&shard_dir, options.shard_database, |uid| check_owner(uid, id, shards))?;
                for name in ["snapshot.bin", "cold.log"] {
                    let path = shard_dir.join(name);
                    match std::fs::symlink_metadata(&path) {
                        Ok(_) => anyhow::bail!(
                            "unsupported legacy shard storage {}; refusing to start without a verified conversion",
                            path.display()
                        ),
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) => return Err(err).with_context(|| format!("inspect {}", path.display())),
                    }
                }
            }
        }
        let resources = Arc::new(ShardResources::load(&options, shards)?);
        let require_storage = options.require_storage_on_start
            || options.shard_database == dtnext_config::ShardDatabase::Sqlite;
        let settings = ShardSettings::from(options);
        anyhow::ensure!((1..=1024).contains(&settings.cache_mib), "invalid shard cache size");
        anyhow::ensure!(!require_storage || settings.log_dir.is_some(), "durable shards need log_dir");
        // 已有分片恢复失败时在收取请求之前退出，防止把存档当成易失的新账号。
        let prepared = (0..shards)
            .map(|id| settings.log_dir.as_deref().map(|root| {
                PreparedStore::open(root, id, settings.cache_mib * 1024 * 1024, settings.database)
                    .with_context(|| format!("open shard storage {id}"))
            }).transpose())
            .collect::<Result<Vec<_>>>()?;
        let social_directory = Arc::new(SocialDirectory::from_stores(&prepared)?);
        let stores = prepared.into_iter()
            .map(|store| store.map(PreparedStore::activate).transpose())
            .collect::<Result<Vec<_>>>()?;
        layout.publish()?;
        let mut handles = Vec::with_capacity(shards);
        let mut controls = Vec::with_capacity(shards);
        let mut joins = Vec::with_capacity(shards);
        for (id, opened) in stores.into_iter().enumerate() {
            let (tx, rx) = mpsc::channel(1024);
            let (ctx_tx, ctx_rx) = mpsc::channel(32);
            let seed = seed.clone();
            let resources = Arc::clone(&resources);
            let settings = settings.clone();
            let directory = Arc::clone(&social_directory);
            let join = std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || run_shard(id, shards, seed, rx, ctx_rx, resources, settings, opened, directory))
                .with_context(|| format!("spawn shard {id}"))?;
            handles.push(ShardHandle { id, tx });
            controls.push(ControlHandle { id, tx: ctx_tx });
            joins.push(join);
        }
        Ok(Self {
            handles,
            controls,
            social_directory,
            team_quest_ids: resources.team_quest_contents.keys().cloned().collect(),
            multiplay_v3_ids: resources.package.as_deref().into_iter()
                .flat_map(dtnext_rules::multiplay_v3::activity_ids).collect(),
            joins: Mutex::new(joins),
        })
    }

    pub fn len(&self) -> usize {
        self.handles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    pub fn registered_social_ids(&self) -> Option<Arc<[String]>> {
        self.handles.iter().all(|handle| !handle.tx.is_closed())
            .then(|| self.social_directory.snapshot())
    }

    pub fn social_name_candidates(&self, name: &str) -> Option<Vec<String>> {
        self.handles.iter().all(|handle| !handle.tx.is_closed())
            .then(|| self.social_directory.candidates(name))
    }

    pub fn is_team_quest(&self, id: &str) -> bool {
        self.team_quest_ids.contains(id)
    }

    pub fn is_multiplay_v3(&self, id: &str) -> bool {
        self.multiplay_v3_ids.contains(id)
    }

    /// 按 uid 选分片。
    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        &self.handles[self.shard_id_for(uid)]
    }

    /// 只读广播查询使用，调用方负责以分片索引遍历。
    pub fn handle_at(&self, index: usize) -> Option<&ShardHandle> {
        self.handles.get(index)
    }

    /// 管理面使用的控制通道路由器，与玩家请求共享同一 UID 分片算法。
    pub fn control_router(&self) -> ControlRouter {
        ControlRouter {
            handles: self.controls.clone(),
        }
    }

    /// 按 uid 选分片索引。
    pub fn shard_id_for(&self, uid: &str) -> usize {
        shard_id_for(uid, self.len())
    }

    /// 先通知所有分片，再由线程返回最终落盘结果。不得在写盘途中超时退出。
    pub fn shutdown(&self) -> Result<()> {
        let mut failures = Vec::new();
        for handle in &self.handles {
            if handle.tx.blocking_send(ShardMessage::Shutdown).is_err() {
                failures.push(format!("shard {}: queue closed before shutdown", handle.id));
            }
        }
        self.join_threads(&mut failures);
        anyhow::ensure!(failures.is_empty(), "shard shutdown failed: {}", failures.join("; "));
        Ok(())
    }

    fn join_threads(&self, failures: &mut Vec<String>) {
        let joins = {
            let mut guard = self
                .joins
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for (id, join) in joins.into_iter().enumerate() {
            match join.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => failures.push(format!("shard {id}: {error:#}")),
                Err(_) => failures.push(format!("shard {id}: worker panicked")),
            }
        }
    }
}

impl Drop for ShardRouter {
    fn drop(&mut self) {
        // 通道关闭 → 分片线程退出；这里不写最终快照（等同进程崩溃语义）。
        self.handles.clear();
        let mut failures = Vec::new();
        self.join_threads(&mut failures);
        for failure in failures {
            tracing::error!(error = %failure, "shard close failed on drop");
        }
    }
}

pub(super) fn shard_id_for(uid: &str, shards: usize) -> usize {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    (hasher.finish() as usize) % shards
}
