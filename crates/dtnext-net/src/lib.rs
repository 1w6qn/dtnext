//! DoctorateNext 网络层（M0：HTTP/1.1 reactor + 静态路由）。
//!
//! 设计见 docs/design.md §3-§4：reactor 负责 accept/解析/路由/写出；
//! M0 先单路由表 + 每请求 task，后续接入分片队列。

pub mod server;
pub mod state;

pub use state::ServerState;