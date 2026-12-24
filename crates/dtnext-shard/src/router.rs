use super::resources::{ShardResources, ShardSettings};
use crate::execution::PlayerTask;
use super::runtime::{run_shard, ShardInbox};
use super::storage::PreparedStore;
use super::*;
pub use crate::control::ControlRequest;
use std::sync::atomic::{AtomicBool, Ordering};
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
    tx: mpsc::Sender<PlayerTask>,
    stopping: Arc<AtomicBool>,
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
        if self.stopping.load(Ordering::Acquire) {
            return Err(ShardDispatchError::Closed);
        }
        let permit = self.tx.reserve().await.map_err(|_| ShardDispatchError::Closed)?;
        let (reply, response) = oneshot::channel();
        permit.send(command.into_task(uid.to_owned(), now, reply));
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
        if self.stopping.load(Ordering::Acquire) {
            return Err(ShardDispatchError::Closed);
        }
        let permit = self.tx.try_reserve().map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => ShardDispatchError::Full,
            mpsc::error::TrySendError::Closed(_) => ShardDispatchError::Closed,
        })?;
        let (reply, response) = oneshot::channel();
        permit.send(task(reply));
        response.await.map_err(|_| ShardDispatchError::ReplyLost)
    }
}

pub type ControlResult<T> = std::result::Result<T, ControlError>;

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

#[derive(Clone)]
pub struct ControlHandle {
    pub id: usize,
    tx: mpsc::Sender<ControlRequest>,
    stopping: Arc<AtomicBool>,
}

impl ControlHandle {
    fn sender(&self) -> std::result::Result<&mpsc::Sender<ControlRequest>, String> {
        if self.stopping.load(Ordering::Acquire) {
            return Err(format!("shard {} is stopping", self.id));
        }
        Ok(&self.tx)
    }

    pub async fn send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.sender()?
            .send(req)
            .await
            .map_err(|_| format!("shard {} control channel is gone", self.id))
    }

    /// 大请求在队列满时立即失败，避免堵住管理线程。
    pub fn try_send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.sender()?.try_send(req).map_err(|err| err.to_string())
    }
}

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

pub struct ShardRouter {
    autochess_edits: tokio::sync::broadcast::Sender<String>,
    handles: Vec<ShardHandle>,
    controls: Vec<ControlHandle>,
    social_directory: Arc<SocialDirectory>,
    team_quest_ids: std::collections::BTreeSet<String>,
    multiplay_v3_ids: std::collections::BTreeSet<String>,
    stopping: Arc<AtomicBool>,
    joins: Mutex<Vec<JoinHandle<Result<()>>>>,
}

impl ShardRouter {
    pub fn subscribe_autochess_edits(&self) -> tokio::sync::broadcast::Receiver<String> {
        self.autochess_edits.subscribe()
    }

    /// 在启动配置库等可写服务之前核对分片数量。0 表示优先使用初次建库时固定的布局。
    pub fn resolve_shards(root: Option<&std::path::Path>, configured: usize) -> Result<usize> {
        Ok(layout::Layout::inspect(root, configured)?.count)
    }

    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let requested = if options.log_dir.is_none() { shards.max(1) } else { shards };
        let layout = layout::Layout::inspect(options.log_dir.as_deref(), requested)?;
        let shards = layout.count;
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
        let mut router = Self {
            autochess_edits: resources.autochess_edits.clone(),
            handles: Vec::with_capacity(shards),
            controls: Vec::with_capacity(shards),
            social_directory,
            team_quest_ids: resources.team_quest_contents.keys().cloned().collect(),
            multiplay_v3_ids: resources.package.as_deref().into_iter()
                .flat_map(dtnext_rules::multiplay_v3::activity_ids).collect(),
            stopping: Arc::new(AtomicBool::new(false)),
            joins: Mutex::new(Vec::with_capacity(shards)),
        };
        for (id, opened) in stores.into_iter().enumerate() {
            let (tx, rx) = mpsc::channel(1024);
            let (ctx_tx, ctx_rx) = mpsc::channel(32);
            let seed = seed.clone();
            let resources = Arc::clone(&resources);
            let settings = settings.clone();
            let directory = Arc::clone(&router.social_directory);
            let inbox = ShardInbox {
                players: rx,
                controls: ctx_rx,
                stopping: Arc::clone(&router.stopping),
            };
            let join = std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || run_shard(id, shards, seed, inbox, resources, settings, opened, directory))
                .with_context(|| format!("spawn shard {id}"))?;
            router.handles.push(ShardHandle { id, tx, stopping: Arc::clone(&router.stopping) });
            router.controls.push(ControlHandle { id, tx: ctx_tx, stopping: Arc::clone(&router.stopping) });
            router.joins.get_mut().expect("unpublished router").push(join);
        }
        Ok(router)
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

    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        &self.handles[self.shard_id_for(uid)]
    }

    /// 只读广播查询使用，调用方负责以分片索引遍历。
    pub fn handle_at(&self, index: usize) -> Option<&ShardHandle> {
        self.handles.get(index)
    }

    pub fn control_router(&self) -> ControlRouter {
        ControlRouter {
            handles: self.controls.clone(),
        }
    }

    pub fn shard_id_for(&self, uid: &str) -> usize {
        shard_id_for(uid, self.len())
    }

    /// 停服不占业务队列容量。先唤醒所有分片，再等待各自排空队列并完成落盘。
    pub fn shutdown(&self) -> Result<()> {
        let mut joins = self.joins.lock().unwrap_or_else(|err| err.into_inner());
        anyhow::ensure!(!self.stopping.swap(true, Ordering::AcqRel), "shard router already stopped");
        for join in joins.iter() {
            join.thread().unpark();
        }
        Self::join_threads(&mut joins)
    }

    fn join_threads(joins: &mut Vec<JoinHandle<Result<()>>>) -> Result<()> {
        let mut failures = Vec::new();
        for (id, join) in joins.drain(..).enumerate() {
            match join.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => failures.push(format!("shard {id}: {error:#}")),
                Err(_) => failures.push(format!("shard {id}: worker panicked")),
            }
        }
        anyhow::ensure!(failures.is_empty(), "shard shutdown failed: {}", failures.join("; "));
        Ok(())
    }
}

impl Drop for ShardRouter {
    fn drop(&mut self) {
        // 启动中途失败也要收回已启动的线程。非显式停服只同步 WAL，不写最终快照。
        self.handles.clear();
        let joins = self.joins.get_mut().unwrap_or_else(|err| err.into_inner());
        if let Err(error) = Self::join_threads(joins) {
            tracing::error!(%error, "shard close failed on drop");
        }
    }
}

pub(super) fn shard_id_for(uid: &str, shards: usize) -> usize {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    (hasher.finish() as usize) % shards
}
