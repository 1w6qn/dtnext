use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use dtnext_data::Package;
use dtnext_rules::autochess::AutoChessData;
use sha2::{Digest, Sha256};

use super::LOG_TARGET;
use crate::multiplayer::autochess::rooms::RoomJournal;
use crate::ShardOptions;

pub(super) struct Catalogs {
    pub(super) regulation: Option<Arc<AutoChessData>>,
    pub(super) season: Option<Arc<AutoChessData>>,
}

fn content_hash(package: &Package, bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(package.content_hash.as_bytes());
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

fn regulation(package: Option<&Package>, path: &Path) -> Result<AutoChessData> {
    let package = package.context("规程活动配置需要数据包")?;
    let bytes =
        std::fs::read(path).with_context(|| format!("读取规程活动表 {}", path.display()))?;
    AutoChessData::load_regulation_json(package, content_hash(package, &bytes), &bytes)
        .with_context(|| format!("解析规程 V3_1 活动表 {}", path.display()))
}

fn season(package: Option<&Package>, path: &Path) -> Result<AutoChessData> {
    let package = package.context("历史卫戍协议需要内容包")?;
    let bytes = std::fs::read(path)
        .with_context(|| format!("读取历史卫戍协议活动表 {}", path.display()))?;
    AutoChessData::load_legacy_json(content_hash(package, &bytes), &bytes)
        .with_context(|| format!("解析历史卫戍协议活动表 {}", path.display()))
}

impl Catalogs {
    pub(super) fn load(options: &ShardOptions) -> Result<Self> {
        let gate = options
            .autochess_hidden_boss
            .clone()
            .map(serde_json::from_value)
            .transpose()
            .context("parse autochess_hidden_boss")?;
        let package = options.package.as_deref();
        let (mut current, mut legacy) = match package.and_then(AutoChessData::load) {
            Some(data) if data.is_legacy() => (None, Some(data)),
            current => (current, None),
        };
        if let Some(path) = &options.autochess_regulation_path {
            current = Some(regulation(package, path)?);
        }
        if let (Some(data), Some(gate)) = (&mut current, gate) {
            data.hidden_boss_gate = gate;
        }
        if let Some(path) = &options.autochess_season_path {
            legacy = Some(season(package, path)?);
        }
        Ok(Self {
            regulation: current.map(Arc::new),
            season: legacy.map(Arc::new),
        })
    }

    pub(super) fn open_rooms(&self, log_dir: Option<&Path>) -> (Option<Arc<RoomJournal>>, bool) {
        let Some(dir) = log_dir else {
            return (None, false);
        };
        // 换包后即使没有卫戍协议目录，已有房间库仍可能留有待发布的玩家提交。
        let create = self.regulation.is_some() || self.season.is_some();
        match RoomJournal::open(dir, create) {
            Ok(journal) => (journal.map(Arc::new), false),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "AutoChess room journal unavailable");
                (None, true)
            }
        }
    }
}
