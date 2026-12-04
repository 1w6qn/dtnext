//! DoctorateNext 核心：配置、时钟、错误与管理命令类型。

pub mod capture;
pub mod clock;
pub mod config;
pub mod error;
pub mod operations;
pub mod plugins;

pub use clock::Clock;
pub use config::{Config, ManageConfig};
pub use error::{Error, Result};
pub use operations::{
    backup as ops_backup, building as ops_building, gold as ops_gold, mail as ops_mail,
    stronghold as ops_stronghold,
};
pub use plugins::{catalog as plugin_catalog, repository as plugin_repository};
