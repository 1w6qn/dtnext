//! DoctorateNext 核心：配置、时钟、错误与管理命令类型。

pub mod capture;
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

pub use clock::Clock;
pub use config::{Config, ManageConfig};
pub use error::{Error, Result};
