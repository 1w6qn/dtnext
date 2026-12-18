//! 管理面（Manage API / Web 控制台）。
//!
//! 设计见 docs/gui-design.md §5/§6：独立监听（默认 127.0.0.1:8444）、token 鉴权、
//! 只读默认，玩家读写走分片控制通道。本 crate 不依赖 dtnext-shard：后端由 dtnext-bin
//! 以 Backend trait 注入。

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
