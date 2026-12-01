//! DoctorateNext 核心：配置、时钟、错误、协议响应构造。
//!
//! M0 只包含 server_time 所需的最小能力；后续由 contract 生成器替换 respond 模块。

pub mod clock;
pub mod ops_backup;
pub mod ops_building;
pub mod ops_gold;
pub mod ops_stronghold;
pub mod ops_mail;
pub mod config;
pub mod error;
pub mod plugin_catalog;
pub mod plugin_repository;
pub mod respond;

pub use clock::Clock;
pub use config::{Config, ManageConfig};
pub use error::{Error, Result};
