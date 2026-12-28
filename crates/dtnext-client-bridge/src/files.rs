use super::{
    plain_metadata, replace_file, source_metadata, BRIDGE_NAME, FILE_LIMIT, ORIGINAL_NAME,
    PROXY_NAME,
};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const BACKUP_LIMIT: u64 = 64 * 1024 * 1024;

pub(super) struct GameFiles {
    pub proxy: PathBuf,
    pub original: PathBuf,
    pub bridge: PathBuf,
}

impl GameFiles {
    pub fn new(game: &Path) -> Self {
        Self {
            proxy: game.join(PROXY_NAME),
            original: game.join(ORIGINAL_NAME),
            bridge: game.join(BRIDGE_NAME),
        }
    }

    pub fn save_original(&self, backup_dir: &Path, expected: &str) -> Result<()> {
        write_backup(backup_dir, &self.proxy, expected)?;
        replace_with_source(&self.proxy, &self.original, expected).context("保存原始 DLL 副本失败")
    }

    pub fn backup_bridge(
        &self,
        old_sha: &str,
        check_existing: impl FnOnce(&Path) -> Result<String>,
    ) -> Result<String> {
        let backup = self.bridge.with_file_name(format!(
            "il2cpp_bridge.before-update.{}.dll",
            &old_sha[..12]
        ));
        if file_exists(&backup)? {
            ensure!(
                check_existing(&backup)? == old_sha,
                "已有旧桥备份与当前文件摘要不符"
            );
        } else {
            replace_with_source(&self.bridge, &backup, old_sha).context("备份旧桥 DLL 失败")?;
        }
        Ok(clean_path(&backup))
    }
}

pub(super) fn clean_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.to_owned()
}

fn digest(path: &Path) -> Result<(u64, String)> {
    let mut input = File::open(path)?;
    let mut hash = Sha256::new();
    let size = io::copy(&mut input, &mut hash)?;
    Ok((size, format!("{:x}", hash.finalize())))
}

pub(super) fn hash_backup(path: &Path) -> Result<String> {
    Ok(digest(path)?.1)
}

fn file_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn optional_hash(path: &Path) -> Result<Option<String>> {
    if !file_exists(path)? {
        return Ok(None);
    }
    let meta = plain_metadata(path, false)?;
    ensure!(
        meta.len() <= FILE_LIMIT,
        "文件超过大小上限 {}",
        path.display()
    );
    Ok(Some(digest(path)?.1))
}

pub(super) fn hash_game_file(path: &Path) -> Result<String> {
    optional_hash(path)?.with_context(|| format!("缺少文件 {}", path.display()))
}

pub(super) struct Source {
    pub path: PathBuf,
    pub sha: String,
}

impl Source {
    pub fn open(path: &Path, empty: &str) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let meta = source_metadata(&path)?;
        let (size, sha) = digest(&path)?;
        ensure!(size == meta.len(), "来源文件在读取期间已变化");
        ensure!(size > 0, "{empty}");
        Ok(Self { path, sha })
    }

    pub fn apply(&self, target: &Path, current: Option<&str>, mismatch: &str) -> Result<bool> {
        let changed = current != Some(self.sha.as_str());
        if changed {
            replace_with_source(&self.path, target, &self.sha)?;
        }
        ensure!(hash_game_file(target)? == self.sha, "{mismatch}");
        Ok(changed)
    }
}

fn stage_copy(dir: &Path, source: &Path, expected: &str, mismatch: &str) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(dir)?;
    let mut input = File::open(source)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    file.as_file().sync_all()?;
    ensure!(format!("{:x}", hash.finalize()) == expected, "{mismatch}");
    Ok(file)
}

fn replace_with_source(source: &Path, target: &Path, expected: &str) -> Result<()> {
    let parent = target.parent().context("目标缺少上级目录")?;
    let file = stage_copy(parent, source, expected, "暂存副本摘要不符")?;
    let temp = file.into_temp_path();
    if target.try_exists()? {
        replace_file(target, &temp)?;
    } else {
        fs::rename(&temp, target)?;
    }
    temp.keep().ok();
    Ok(())
}

fn write_backup(dir: &Path, source: &Path, original_sha: &str) -> Result<()> {
    source_metadata(source)?;
    fs::create_dir_all(dir)?;
    let backup = dir.join(format!(
        "d3dcompiler_47.{}.original.dll",
        &original_sha[..12]
    ));
    if file_exists(&backup)? {
        let meta = source_metadata(&backup)?;
        ensure!(meta.len() <= BACKUP_LIMIT, "备份文件过大");
        ensure!(
            hash_backup(&backup)? == original_sha,
            "已有备份与原始 DLL 摘要不符"
        );
    } else {
        let file = stage_copy(dir, source, original_sha, "备份时原始 DLL 已变化")?;
        file.persist(&backup).map_err(|e| e.error)?;
    }
    Ok(())
}
