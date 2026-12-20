//! 管理面（Manage API / Web 控制台）。
//!
//! 管理面独立监听，默认只读。dtnext-bin 通过 Backend 注入分片控制通道，
//! 管理面无需直接依赖 dtnext-shard。

pub mod auth;
pub mod backend;
pub mod client;
mod catalog;
pub mod http;
pub mod session;
pub mod token;

pub use backend::{
    Backend, BackendError, CaptureIngest, CaptureIngestItem,
    PartitionRead, PlayerList, PlayerListEntry, PlayerMeta, SaveImport, SaveImportError, SaveImportMode,
    ShardStat,
};
pub use catalog::{Catalog, CatalogEntry};
pub use session::{Role, Sessions};
pub use token::TokenFile;

use std::time::Instant;

/// 管理面运行上下文（由 dtnext-bin 构造）。
pub struct ManageContext<B: Backend> {
    pub cfg: dtnext_config::ManageConfig,
    pub backend: B,
    pub token: TokenFile,
    pub started: Instant,
    pub sessions: Sessions,
    pub readonly: bool,
    pub version: String,
    pub console: bool,
    pub catalog: Catalog,
    /// 摘要由服务启动时装配，仅在已鉴权的概览返回。
    pub runtime_resources: Option<serde_json::Value>,
    /// Process default projected by the same rules as AP settlement, never a player lookup.
    pub runtime_ap_regeneration: serde_json::Value,
    pub lua_console_game_port: Option<u16>,
    pub clock: dtnext_config::clock::Clock,
}

impl<B: Backend> ManageContext<B> {
    pub fn new(
        cfg: dtnext_config::ManageConfig,
        backend: B,
        token: TokenFile,
        version: String,
    ) -> Self {
        let readonly = cfg.readonly;
        let console = cfg.enable_console;
        Self {
            cfg,
            backend,
            token,
            started: Instant::now(),
            sessions: Sessions::default(),
            readonly,
            version,
            console,
            catalog: Catalog::default(),
            runtime_resources: None,
            runtime_ap_regeneration: serde_json::Value::Null,
            lua_console_game_port: None,
            clock: dtnext_config::clock::Clock::new(None),
        }
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

/// 启动管理面：绑定地址并serve直到 shutdown 触发。
pub async fn serve<B: Backend + 'static>(
    addr: String,
    ctx: ManageContext<B>,
    shutdown: tokio::sync::oneshot::Receiver<()>,
) -> std::io::Result<()> {
    http::serve(addr, ctx, shutdown).await
}
