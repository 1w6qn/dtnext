//! 原子更新官服导入文件；调用方持有活动会话锁。
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;
use tempfile::NamedTempFile;

use super::Session;

fn stage(path: &Path) -> Result<NamedTempFile> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let file = NamedTempFile::new_in(parent)?;
    if let Ok(meta) = fs::metadata(path) {
        file.as_file().set_permissions(meta.permissions())?;
    }
    Ok(file)
}

fn replace(file: NamedTempFile, path: &Path) -> Result<()> {
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

pub(super) fn write_bytes(path: &Path, data: &[u8]) -> Result<()> {
    let result = (|| {
        let mut file = stage(path)?;
        file.write_all(data)?;
        replace(file, path)
    })();
    result.with_context(|| format!("写入 {} 失败", path.display()))
}

pub(super) fn write_json(path: &Path, value: &Value) -> Result<()> {
    write_bytes(path, &serde_json::to_vec(value)?)
}

pub(super) fn publish_account(path: &Path, user: &Value, session: &mut Session) -> Result<()> {
    // 先保留旧快照。若启用会话失败，恢复原快照或移除新建快照。
    let previous = match File::open(path) {
        Ok(mut old) => {
            let mut snapshot = stage(path)?;
            io::copy(&mut old, &mut snapshot)?;
            Some(snapshot)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("读取原官服存档失败"),
    };
    write_json(path, user)?;
    if let Err(error) = session.publish() {
        let rollback = match previous {
            Some(snapshot) => replace(snapshot, path),
            None => fs::remove_file(path).map_err(Into::into),
        };
        rollback.with_context(|| format!("启用新会话失败，且旧快照恢复失败：{error:#}"))?;
        return Err(error);
    }
    Ok(())
}
