//! DoctorateNext 网络层（M1：HTTP/1.1 reactor + 单路由表）。
//!
//! 设计见 docs/design.md §3-§4：reactor 负责 accept/解析/路由/写出；
//! 每请求投递到 uid 所属分片，重响应在分片线程完成。

pub mod arkhub;
pub mod assets;
pub mod autochess;
mod bindings;
pub mod capture;
pub mod enemy_duel;
mod gallery;
pub mod multiplay;
mod multiplay_client_logs;
pub mod multiplay_v3;
mod multipart;
mod user_accounts;
pub use user_accounts::provision_from_reader as provision_user_from_reader;
pub mod server;
pub mod plugin_delivery;
pub mod social;
pub mod state;

pub use capture::Capture;
pub use social::SocialStore;
pub use state::{AuthMode, ServerState};
