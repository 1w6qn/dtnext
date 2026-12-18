//! 网络层负责协议解析、路由和写回。玩家请求按 UID 投递，重响应由所属分片编码。

pub mod arkhub;
pub mod assets;
pub mod autochess;
mod bindings;
pub mod capture;
pub mod enemy_duel;
mod gallery;
mod gateway_address;
pub mod multiplay;
mod multiplay_client_logs;
pub mod multiplay_v3;
mod multipart;
mod user_accounts;
pub use user_accounts::provision_from_reader as provision_user_from_reader;
pub mod server;
pub mod plugin_delivery;
pub mod state;

pub use capture::Capture;
pub use state::{AuthMode, ServerState};
