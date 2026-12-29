use anyhow::{Context, Result, ensure};

use serde_json::Value;
pub(crate) use crate::native::versions::tool_binary;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn safe_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return false;
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return false;
        };
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        path.is_absolute()
            && letter.is_ascii_alphabetic()
            // DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_RAMDISK. Never a mapped share.
            && matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

pub fn local(path: &str) -> Result<PathBuf> {
    let path = Path::new(path.trim());
    ensure!(safe_path(path), "请选择本机磁盘的绝对路径。");
    let path = path.canonicalize().context("路径不存在或不可读")?;
    ensure!(safe_path(&path), "路径实际指向网络目录或不可用磁盘。");
    Ok(path)
}
pub(crate) fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub(crate) fn read_limit(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "文件超过读取上限");
    Ok(bytes)
}
pub fn read_json(path: &Path, limit: u64) -> Result<Value> {
    let bytes = read_limit(path, limit)
        .with_context(|| tr_format!("无法读取 {}", "Could not read {}", path.display()))?;
    Ok(
        dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .context("JSON 文件无效")?,
    )
}
pub fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd);
    #[cfg(windows)]
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    cmd
}

pub fn subdirs(repo: &Path, parts: &[&str]) -> Result<PathBuf> {
    let mut parent = repo.to_owned();
    for part in parts {
        let next = parent.join(part);
        match fs::create_dir(&next) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        parent = next.canonicalize()?;
        ensure!(
            parent.is_dir() && parent.starts_with(repo),
            "报告目录不在本仓库中。"
        );
    }
    Ok(parent)
}

pub fn scratch_environment(cmd: &mut Command, dir: &Path) {
    for name in ["TEMP", "TMP", "TMPDIR"] {
        cmd.env(name, crate::path_text(dir));
    }
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONUTF8", "1");
}
