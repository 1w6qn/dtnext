pub(super) mod redb;
pub(super) mod sqlite;

use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Redb,
    Sqlite,
}
impl Backend {
    fn filename(self) -> &'static str {
        match self {
            Self::Redb => crate::PLAYER_DB_FILE,
            Self::Sqlite => crate::SQLITE_SHARD_FILE,
        }
    }

    pub fn validate_directory(self, dir: &Path, check: &dyn Fn(&str) -> Result<()>) -> Result<()> {
        if let Some(found) = inspect_directory(dir, Some(check))? {
            ensure!(
                found == self,
                "expected {self:?}, found {found:?} in {}",
                dir.display()
            );
        }
        Ok(())
    }

    pub fn open_directory(self, dir: &Path, cache_bytes: usize) -> Result<crate::PlayerStore> {
        let path = dir.join(self.filename());
        match self {
            Self::Redb => crate::PlayerStore::redb(&path, cache_bytes),
            Self::Sqlite => crate::PlayerStore::sqlite(&path, cache_bytes),
        }
    }

    fn validate_schema(
        self,
        path: &Path,
        check: Option<&dyn Fn(&str) -> Result<()>>,
    ) -> Result<()> {
        match self {
            Self::Redb => redb::validate_schema(path, check),
            Self::Sqlite => sqlite::validate_schema(path, check),
        }
    }

    pub(super) fn prepare_open(self, path: &Path) -> Result<bool> {
        if let Some(dir) = path.parent() {
            let installed = inspect_directory(dir, None)?;
            if path == dir.join(self.filename()) {
                ensure!(
                    installed.is_none_or(|backend| backend == self),
                    "mixed player-store backends at {}",
                    dir.display()
                );
                return Ok(installed.is_some());
            }
        }
        let exists = preflight(path, self)?;
        if exists {
            self.validate_schema(path, None)?;
        }
        Ok(exists)
    }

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

/// 仅检查文件及格式标记，避免创建目录、数据库或 SQLite 共享内存。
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

/// 初始化落盘后才发布标记，崩溃留下的无标记数据库不可复用。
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

/// 新分片可以没有基线，但不接受孤立的日志。
pub fn validate_player_store_directory(dir: &Path) -> Result<()> {
    inspect_directory(dir, None).map(|_| ())
}

fn inspect_directory(
    dir: &Path,
    check: Option<&dyn Fn(&str) -> Result<()>>,
) -> Result<Option<Backend>> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let backend = match (
        preflight(&dir.join(crate::PLAYER_DB_FILE), Backend::Redb)?,
        preflight(&dir.join(crate::SQLITE_SHARD_FILE), Backend::Sqlite)?,
    ) {
        (true, true) => anyhow::bail!("mixed player-store backends at {}", dir.display()),
        (true, false) => Some(Backend::Redb),
        (false, true) => Some(Backend::Sqlite),
        (false, false) => None,
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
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
            !sqlite_sidecar || backend == Some(Backend::Sqlite),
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
            !app_wal || backend.is_some(),
            "application WAL has no current-format player baseline at {}",
            dir.display()
        );
    }
    crate::wal::validate_directory_format(dir)?;
    if let Some(kind) = backend {
        kind.validate_schema(&dir.join(kind.filename()), check)?;
    }
    Ok(backend)
}

/// 启动预检只遍历分片目录，不把导入文件和导出的 JSON 当成数据库。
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
