//! Player-store v2 gate. Legacy data is rejected before a writable database is opened.
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(crate) enum Backend {
    Redb,
    Sqlite,
}
impl Backend {
    fn marker(self) -> &'static [u8] {
        match self {
            Self::Redb => b"DTNEXT-PLAYER-STORE\nschema=2\npartitions=1\nbackend=redb\n",
            Self::Sqlite => b"DTNEXT-PLAYER-STORE\nschema=2\npartitions=1\nbackend=sqlite\n",
        }
    }
}

fn sidecar(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".format");
    PathBuf::from(name)
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.file_type().is_file(),
                "player-store path is not a regular file: {}",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("inspect {}", path.display())),
    }
}

/// Check only files; never create a directory, lock file, SQLite shm, or database.
/// Returns whether a current-format database already exists.
pub(crate) fn preflight(path: &Path, backend: Backend) -> Result<bool> {
    let exists = present(path)?;
    let marker = sidecar(path);
    let marked = present(&marker)?;
    ensure!(exists == marked,
        "unsupported or incomplete player store at {}; use a fresh isolated log_dir (no automatic migration)", path.display());
    if exists {
        let mut bytes = Vec::new();
        fs::File::open(&marker)?
            .take(1024)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes == backend.marker(),
            "unknown player-store format at {}; use a fresh isolated log_dir",
            path.display()
        );
    }
    Ok(exists)
}

/// Publish only after a genuinely new database has durably initialized its schema.
/// A crash before publication leaves an unmarked database which is deliberately refused.
pub(crate) fn publish(path: &Path, backend: Backend) -> Result<()> {
    let marker = sidecar(path);
    ensure!(
        !marker.try_exists()?,
        "player-store marker already exists: {}",
        marker.display()
    );
    let mut stage_name = marker.as_os_str().to_os_string();
    stage_name.push(".new");
    let stage = PathBuf::from(stage_name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage)?;
    file.write_all(backend.marker())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&stage, &marker)
        .with_context(|| format!("publish player-store marker {}", marker.display()))?;
    Ok(())
}

/// Validate one shard without opening any database for writing.
/// Empty directories are allowed. Old baseline files and orphaned logs are not.
pub fn validate_player_store_directory(dir: &Path) -> Result<()> {
    validate_player_store_owners(dir, None)
}

/// 在只读预检中同时核对可见玩家的分片归属；修复后的完整目录另由分片层校验。
pub fn validate_player_store_owners(dir: &Path, check: Option<&dyn Fn(&str) -> Result<()>>) -> Result<()> {
    let redb = dir.join(crate::PLAYER_DB_FILE);
    let sqlite = dir.join(crate::SQLITE_SHARD_FILE);
    let has_redb = preflight(&redb, Backend::Redb)?;
    let has_sqlite = preflight(&sqlite, Backend::Sqlite)?;
    ensure!(
        !(has_redb && has_sqlite),
        "mixed player-store backends at {}",
        dir.display()
    );
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("inspect {}", dir.display())),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let sqlite_sidecar = name == "state.sqlite3-wal"
            || name == "state.sqlite3-shm"
            || name == "state.sqlite3-journal";
        ensure!(
            !sqlite_sidecar || has_sqlite,
            "SQLite baseline missing at {}",
            dir.display()
        );
        ensure!(
            !name.ends_with(".format.new"),
            "incomplete player-store initialization at {}",
            dir.display()
        );
        let app_wal = name.starts_with("wal-") && name.ends_with(".log");
        ensure!(
            !app_wal || has_redb || has_sqlite,
            "application WAL has no current-format player baseline at {}",
            dir.display()
        );
    }
    crate::wal::validate_directory_format(dir)?;
    if has_redb {
        crate::redb_backend::validate_schema(&redb, check)?;
    }
    if has_sqlite {
        crate::sqlite::validate_schema(&sqlite, check)?;
    }
    Ok(())
}

/// Startup preflight: call before opening config/account databases or other mutable state.
/// Only player shard directories are in scope; imports and JSON exports are not disk stores.
pub fn validate_player_store_root(root: &Path) -> Result<()> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("inspect player store root {}", root.display()))
        }
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("shard-") {
            continue;
        }
        ensure!(
            entry.file_type()?.is_dir(),
            "shard is not a regular directory: {}",
            entry.path().display()
        );
        validate_player_store_directory(&entry.path())?;
    }
    Ok(())
}
