//! 分片路由表、发送句柄与管理控制通道。

use super::runtime::run_shard;
use super::*;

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

// ---------------------------------------------------------------------------
// 管理面只读控制通道（docs/gui-design.md 约束 3：读 = 分片控制通道）
//
// 每条分片除玩家请求通道外，另有一条小深度的有界控制队列。管理线程不持有玩家
// 状态指针，只把 ControlRequest 投进来，由分片线程在玩家请求的空隙里执行。
// 控制命令全部只读；失败只影响该条回包，不会改变分片状态或中断分片循环。
// ---------------------------------------------------------------------------

/// 管理面读命令入口。
pub enum ControlRequest {
    /// 分片概要：玩家数、容量、持久化状态与 WAL 字节数。
    Stats {
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 列出当前驻留内存的玩家 uid；不会为了列表去物化新玩家。
    ListPlayers {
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
        reply: tokio::sync::oneshot::Sender<ControlResult>,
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
    Players(Vec<ControlPlayer>),
    PlayerMeta(Option<ControlPlayerMeta>),
    Partition(Option<Vec<u8>>),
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

/// 玩家列表项。
#[derive(Debug, Clone)]
pub struct ControlPlayer {
    pub uid: String,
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
    tx: std::sync::mpsc::SyncSender<ControlRequest>,
}

impl ControlHandle {
    /// 投递一条控制命令。队列深度 32，满时阻塞：调用方（管理面）需自行加超时，
    /// 不能用无界等待拖住自己的响应线程。
    pub fn send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.tx
            .send(req)
            .map_err(|_| format!("shard {} control channel is gone", self.id))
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
    shards: usize,
    joins: Mutex<Vec<Option<JoinHandle<()>>>>,
}

impl ShardRouter {
    /// 启动 N 个分片；每个分片维护自己的玩家 map 与持久化目录。
    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let shards = shards.max(1);
        // 启动前验证种子可加载，避免运行期才暴露坏存档。
        seed.load().context("validate player seed")?;
        // 静态配置统一从配置库（data/config.redb）读取；外置 JSON 只是首次导入来源。
        let config_store = options.config.clone();
        let load_blobs = |prefix: &str| -> dtnext_rules::MemorySource {
            let mut source = dtnext_rules::MemorySource::new();
            let Some(store) = config_store.as_ref() else {
                return source;
            };
            match store.config_keys(prefix) {
                Ok(keys) => {
                    for key in keys {
                        match store.config_get(&key) {
                            Ok(Some(bytes)) => {
                                if let Some(name) = key.strip_prefix(prefix) {
                                    source.insert(name.to_string(), bytes);
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                tracing::warn!(key = %key, error = %err, "read config row failed")
                            }
                        }
                    }
                }
                Err(err) => tracing::warn!(prefix, error = %err, "list config keys failed"),
            }
            source
        };
        let shop_source = load_blobs("shop/");
        let depot_source = load_blobs("depot/");
        // 凭证表只读，一次性加载后各分片共享（缺失/非法 -> 干员凭证池禁用，其余凭证照常）。
        let voucher = match depot_source.blob("voucher.json") {
            Some(bytes) => match dtnext_rules::VoucherTable::from_json(&bytes) {
                Ok(table) => {
                    tracing::info!(entries = table.len(), "voucher table loaded (config db)");
                    Some(Arc::new(table))
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "voucher table invalid; char voucher pools disabled"
                    );
                    None
                }
            },
            None => None,
        };
        let shop = match dtnext_rules::ShopTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    loaded = tables.loaded_lists(),
                    "shop static tables loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "shop static tables invalid; shop lists disabled"
                );
                None
            }
        };
        let template_shop = match dtnext_rules::TemplateShopTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    shops = tables.shop_count(),
                    "template shop static table loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "template shop static table missing; templateShop endpoints degraded"
                );
                None
            }
        };
        let pay = match dtnext_rules::PayTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    products = tables.product_count(),
                    "pay product table loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "pay product table missing; pay endpoints degraded"
                );
                None
            }
        };
        let crisis = if config_store.is_some() {
            let v1_source = load_blobs("crisis/");
            let v2_source = load_blobs("crisisV2/");
            let tables = dtnext_rules::CrisisTables::from_source(
                &v1_source,
                &v2_source,
                &options.crisis_v1_season,
                &options.crisis_v2_season,
            );
            tracing::info!(
                v1_loaded = tables.v1_data().is_some(),
                v2_loaded = tables.v2_info().is_some(),
                v1_season = %tables.v1_season,
                v2_season = %tables.v2_season,
                "crisis static tables loaded (config db)"
            );
            Some(Arc::new(tables))
        } else {
            None
        };
        let rune_archive = Arc::new(dtnext_rules::rune::Tables::bundled(
            options.rune_archive_day,
        )?);
        let gacha = match (options.package.as_deref(), config_store.as_ref()) {
            (Some(package), Some(store)) => {
                let detail = match store.config_get("gacha/gacha_detail_table.json") {
                    Ok(Some(bytes)) => serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
                    Ok(None) => None,
                    Err(err) => {
                        tracing::warn!(error = %err, "read gacha detail row failed");
                        None
                    }
                };
                let tables = dtnext_rules::GachaTables::load_with_detail(package, detail.as_ref());
                tracing::info!(
                    pools = tables.pool_count(),
                    details = tables.detail_count(),
                    "gacha static tables loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            _ => None,
        };
        let recal_rune = Arc::new(
            options
                .package
                .as_deref()
                .map(dtnext_rules::RecalRuneTables::load)
                .unwrap_or_default(),
        );
        if recal_rune.season_count() > 0 {
            tracing::info!(
                seasons = recal_rune.season_count(),
                "recalRune static tables loaded"
            );
        }
        let training_ground = Arc::new(
            options
                .package
                .as_deref()
                .map(dtnext_rules::TrainingGroundTables::load)
                .unwrap_or_default(),
        );
        if training_ground.stage_count() > 0 {
            tracing::info!(
                stages = training_ground.stage_count(),
                reward = training_ground
                    .reward()
                    .map(|item| item.id.as_str())
                    .unwrap_or(""),
                "trainingGround static tables loaded"
            );
        }
        let mail_seed =
            match config_store
                .as_ref()
                .and_then(|store| match store.config_get("mail/seed.json") {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        tracing::warn!(error = %err, "read mail seed row failed");
                        None
                    }
                }) {
                Some(bytes) => match dtnext_mail::load_seed_bytes(&bytes) {
                    Ok(seed) => {
                        tracing::info!(
                            templates = seed.len(),
                            "mail seed templates loaded (config db)"
                        );
                        seed
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "mail seed row invalid; no seed mail");
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };
        let mail_legacy_path = options.mail_legacy_path.clone();
        let mut handles = Vec::with_capacity(shards);
        let mut controls = Vec::with_capacity(shards);
        let mut joins = Vec::with_capacity(shards);
        for id in 0..shards {
            let (tx, rx) = sync_channel(1024);
            // 管理面读通道：与玩家请求通道相互独立的小深度有界队列（深度 32）。
            // 控制命令积压时只阻塞管理面，不给玩家热路径增加等待。
            let (ctx_tx, ctx_rx) = sync_channel::<ControlRequest>(32);
            let seed = seed.clone();
            let log_dir = options.log_dir.clone();
            let package = options.package.clone();
            let voucher = voucher.clone();
            let shop = shop.clone();
            let template_shop = template_shop.clone();
            let crisis = crisis.clone();
            let rune_archive = rune_archive.clone();
            let gacha = gacha.clone();
            let pay = pay.clone();
            let pay_orders_path = options.pay_orders_path.clone();
            let mail_seed = mail_seed.clone();
            let mail_legacy_path = mail_legacy_path.clone();
            let recal_rune = recal_rune.clone();
            let training_ground = training_ground.clone();
            let shop_free_cash = options.shop_free_cash;
            let max_players = options.max_players_per_shard.max(1);
            let snapshot_interval_ms = options.snapshot_interval_ms;
            let specialization_time_zero = options.specialization_time_zero;
            let join = std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || {
                    run_shard(
                        id,
                        seed,
                        rx,
                        ctx_rx,
                        log_dir,
                        package,
                        voucher,
                        shop,
                        template_shop,
                        crisis,
                        rune_archive,
                        gacha,
                        pay,
                        pay_orders_path,
                        mail_seed,
                        mail_legacy_path,
                        recal_rune,
                        shop_free_cash,
                        training_ground,
                        max_players,
                        snapshot_interval_ms,
                        specialization_time_zero,
                    )
                })
                .with_context(|| format!("spawn shard {id}"))?;
            handles.push(ShardHandle { id, tx });
            controls.push(ControlHandle { id, tx: ctx_tx });
            joins.push(Some(join));
        }
        Ok(Self {
            handles,
            controls,
            shards,
            joins: Mutex::new(joins),
        })
    }

    pub fn len(&self) -> usize {
        self.shards
    }

    pub fn is_empty(&self) -> bool {
        self.shards == 0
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
        shard_id_for(uid, self.shards)
    }

    /// 优雅关停：每片写最终快照并等线程退出。
    pub fn shutdown(&self) {
        for handle in &self.handles {
            let (tx, rx) = std::sync::mpsc::channel();
            if handle.send(ShardRequest::Shutdown { reply: tx }).is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(30));
            }
        }
        self.join_threads();
    }

    fn join_threads(&self) {
        let joins = {
            let mut guard = self
                .joins
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for join in joins.into_iter().flatten() {
            let _ = join.join();
        }
    }
}

impl Drop for ShardRouter {
    fn drop(&mut self) {
        // 通道关闭 → 分片线程退出；这里不写最终快照（等同进程崩溃语义）。
        self.handles.clear();
        self.join_threads();
    }
}

fn shard_id_for(uid: &str, shards: usize) -> usize {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    (hasher.finish() as usize) % shards
}
