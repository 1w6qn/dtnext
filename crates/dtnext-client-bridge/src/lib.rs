//! 桌面端和 xtask 共用的客户端桥安装、更新与恢复入口。

use anyhow::{ensure, Context, Result};
use serde::Serialize;
#[cfg(windows)]
use std::io;
use std::{
    fs::{self, Metadata},
    path::{Component, Path, PathBuf},
    process::Command,
};

#[cfg(windows)]
mod deploy;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod record;
#[cfg(windows)]
pub mod restore;

#[cfg(windows)]
pub use deploy::{install, update};

pub const LOADER_DIR: &str = "tools/il2cpp/bridge/loader";
pub const LOADER_DIST: &str = "tools/il2cpp/bridge/loader/dist";
pub const PROXY_NAME: &str = "d3dcompiler_47.dll";
pub const ORIGINAL_NAME: &str = "d3dcompiler_47_orig.dll";
pub const BRIDGE_NAME: &str = "il2cpp_bridge.dll";
const STATE_NAME: &str = "install.state.json";
const FILE_LIMIT: u64 = 128 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub action: &'static str,
    pub game_dir: String,
    pub state_path: String,
    pub proxy_sha256: String,
    pub original_sha256: String,
    pub bridge_sha256: String,
    pub changed: bool,
    pub backup: Option<String>,
    pub installed_at: String,
    pub updated_at: String,
}

pub fn default_state_path(repo: &Path) -> PathBuf {
    repo.join(LOADER_DIR).join(STATE_NAME)
}

pub fn default_proxy_path(repo: &Path) -> PathBuf {
    repo.join(LOADER_DIST).join(PROXY_NAME)
}

pub fn default_bridge_path(repo: &Path) -> PathBuf {
    repo.join("target/debug").join(BRIDGE_NAME)
}

#[cfg(windows)]
fn local_disk_path(path: &Path) -> bool {
    use std::path::Prefix;
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)
                if matches!(drive, b'D'..=b'Z' | b'd'..=b'z')))
}
#[cfg(not(windows))]
fn local_disk_path(path: &Path) -> bool {
    matches!(
        path.as_os_str().as_encoded_bytes(),
        [b'D'..=b'Z' | b'd'..=b'z', b':', b'\\' | b'/', ..]
    )
}
fn plain_metadata(path: &Path, directory: bool) -> Result<Metadata> {
    ensure!(
        local_disk_path(path) && !path.components().any(|c| c == Component::ParentDir),
        "只接受非 C 盘的本机绝对路径，且不能包含上级目录"
    );
    for part in path.ancestors().skip(1) {
        let meta = fs::symlink_metadata(part)
            .with_context(|| format!("路径不可访问 {}", part.display()))?;
        ensure!(
            meta.is_dir() && !is_reparse(&meta),
            "路径包含非常规目录 {}",
            part.display()
        );
    }
    let meta = fs::symlink_metadata(path)?;
    ensure!(!is_reparse(&meta), "路径不能经过链接或重解析点");
    ensure!(
        if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "不是预期的{} {}",
        if directory { "目录" } else { "普通文件" },
        path.display()
    );
    Ok(meta)
}

fn source_metadata(path: &Path) -> Result<Metadata> {
    let path = std::path::absolute(path)?;
    ensure!(
        !path.components().any(|c| c == Component::ParentDir),
        "来源路径不能包含上级目录"
    );
    for part in path.ancestors().skip(1) {
        let meta = fs::symlink_metadata(part)?;
        ensure!(
            meta.is_dir() && !is_reparse(&meta),
            "来源路径包含非常规目录 {}",
            part.display()
        );
    }
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        !is_reparse(&meta) && meta.is_file(),
        "来源必须为普通文件 {}",
        path.display()
    );
    ensure!(
        meta.len() <= FILE_LIMIT,
        "来源文件超过大小上限 {}",
        path.display()
    );
    Ok(meta)
}

#[cfg(windows)]
fn is_reparse(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse(_: &Metadata) -> bool {
    false
}

#[cfg(windows)]
fn require_closed() -> Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::*,
    };
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut item = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = unsafe { Process32FirstW(raw, &mut item) };
    while found != 0 {
        let end = item
            .szExeFile
            .iter()
            .position(|&v| v == 0)
            .unwrap_or(item.szExeFile.len());
        let name = String::from_utf16_lossy(&item.szExeFile[..end]);
        ensure!(
            !name.eq_ignore_ascii_case("Arknights.exe")
                && !name.eq_ignore_ascii_case("Hypergryph Launcher.exe"),
            "请先正常退出游戏和启动器"
        );
        found = unsafe { Process32NextW(raw, &mut item) };
    }
    let err = io::Error::last_os_error();
    ensure!(
        err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32),
        "无法确认游戏已退出，{err}"
    );
    Ok(())
}

#[cfg(windows)]
fn replace_file(target: &Path, pending: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let target = wide(target);
    let pending = wide(pending);
    if unsafe { ReplaceFileW(target.as_ptr(), pending.as_ptr(), null(), 0, null(), null()) } == 0 {
        return Err(io::Error::last_os_error()).context("替换文件失败，保留备份和安装记录");
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn install(
    _game_dir: &Path,
    _bridge_dll: &Path,
    _proxy_dll: &Path,
    _state_path: &Path,
) -> Result<Outcome> {
    anyhow::bail!("客户端桥安装仅适用于 Windows")
}

#[cfg(not(windows))]
pub fn update(_game_dir: &Path, _bridge_dll: &Path, _state_path: &Path) -> Result<Outcome> {
    anyhow::bail!("客户端桥更新仅适用于 Windows")
}

fn find_gcc() -> Result<PathBuf> {
    if let Some(cc) = std::env::var_os("CC").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(cc);
        if path.is_file() {
            return Ok(path);
        }
    }
    let mut candidates = Vec::new();
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(program_files).join("msys64/mingw64/bin/gcc.exe"));
    }
    candidates.extend([
        PathBuf::from(r"D:\Program Files\msys64\mingw64\bin\gcc.exe"),
        PathBuf::from(r"C:\msys64\mingw64\bin\gcc.exe"),
    ]);
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join("gcc.exe"));
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .context("找不到 mingw-w64 的 gcc.exe；请设置 CC 或安装 msys64 mingw64")
}

pub fn proxy_build_command(repo: &Path) -> Result<Command> {
    ensure!(cfg!(windows), "客户端桥代理仅支持 Windows");
    let loader = repo.join(LOADER_DIR);
    let dist = repo.join(LOADER_DIST);
    plain_metadata(&loader.join("proxy.c"), false).context("缺少代理源码")?;
    plain_metadata(&loader.join("d3dcompiler_47.def"), false).context("缺少代理导出定义")?;
    let gcc = find_gcc()?;
    let mut cmd = Command::new(gcc);
    cmd.current_dir(&loader)
        .arg("-shared")
        .arg("-O2")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-o")
        .arg(dist.join(PROXY_NAME))
        .arg(loader.join("proxy.c"))
        .arg(loader.join("d3dcompiler_47.def"))
        .arg("-static-libgcc");
    Ok(cmd)
}

pub fn build_proxy(repo: &Path) -> Result<PathBuf> {
    let mut command = proxy_build_command(repo)?;
    fs::create_dir_all(repo.join(LOADER_DIST))?;
    let status = command.status().context("无法启动 gcc 构建代理加载器")?;
    ensure!(status.success(), "gcc 构建代理加载器失败 ({status})");
    let path = default_proxy_path(repo);
    ensure!(source_metadata(&path)?.len() > 0, "代理 DLL 为空");
    Ok(path)
}
