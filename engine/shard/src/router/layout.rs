//! 分片数量参与 UID 路由。已有基线不能按当前 CPU 数重新分布。
use anyhow::{ensure, Context, Result};
use dtnext_store::{PLAYER_DB_FILE, SQLITE_SHARD_FILE};
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MARKER: &str = "dtnext-shards.format";
const PREFIX: &str = "DTNEXT-SHARDS:1:";

pub(super) struct Layout {
    pub(super) count: usize,
    publish: Option<PathBuf>,
}

impl Layout {
    pub(super) fn inspect(root: Option<&Path>, configured: usize) -> Result<Self> {
        let mut layout = Self {
            count: if configured == 0 {
                std::thread::available_parallelism().map_or(1, usize::from)
            } else {
                configured
            },
            publish: None,
        };
        let Some(root) = root else { return Ok(layout) };
        let marker = root.join(MARKER);
        let marked = match fs::symlink_metadata(&marker) {
            Ok(meta) => {
                ensure!(meta.is_file() && meta.len() <= 64, "invalid shard layout {}", marker.display());
                let mut text = String::new();
                fs::File::open(&marker)?.take(65).read_to_string(&mut text)?;
                let n = text.strip_prefix(PREFIX).and_then(|s| s.strip_suffix('\n'))
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|&n| n > 0 && text == format!("{PREFIX}{n}\n"))
                    .with_context(|| format!("invalid shard layout {}", marker.display()))?;
                ensure!(configured == 0 || configured == n,
                    "shard layout mismatch at {}: configured {configured}, recorded {n}; use shards = {n} or a new log_dir", root.display());
                layout.count = n;
                true
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
            Err(err) => return Err(err.into()),
        };

        let mut present = BTreeSet::new();
        let entries = match fs::read_dir(root) {
            Ok(entries) => Some(entries),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        for entry in entries.into_iter().flatten() {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.to_ascii_lowercase().starts_with("shard-") {
                continue;
            }
            ensure!(entry.file_type()?.is_dir(), "invalid shard directory {}", entry.path().display());
            let path = entry.path();
            if !path.join(PLAYER_DB_FILE).try_exists()? && !path.join(SQLITE_SHARD_FILE).try_exists()? {
                // 预建空目录不是基线；孤立的 WAL、格式标记等不能当作空根。
                dtnext_store::validate_player_store_directory(&path)?;
                continue;
            }
            let id = name.strip_prefix("shard-").and_then(|s| s.parse::<usize>().ok())
                .filter(|id| name == format!("shard-{id}"))
                .with_context(|| format!("noncanonical shard directory {}", path.display()))?;
            present.insert(id);
        }
        if !marked && present.is_empty() {
            layout.publish = Some(marker);
        } else {
            // 无标记目录可能是中断的首次初始化或缺少尾部分片，不能据此推算或补写数量。
            ensure!(present.iter().copied().eq(0..layout.count),
                "shard layout mismatch at {}: expected 0..{} (exclusive), found {present:?}; verify the original shards setting and restore a complete backup before restarting",
                root.display(), layout.count);
        }
        Ok(layout)
    }

    pub(super) fn publish(self) -> Result<()> {
        if let Some(path) = self.publish {
            let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&path)
                .with_context(|| format!("create shard layout {}", path.display()))?;
            writeln!(file, "{PREFIX}{}", self.count)?;
            file.sync_all()?;
        }
        Ok(())
    }
}
