//! 客户端桥代理加载器与安装记录的纯 Rust 操作。
//!
//! 安装、更新和恢复共用同一份路径校验、摘要核对与原子替换规则；桌面端和
//! `cargo xtask` 都从这里进入，不在脚本或界面里重复实现文件事务。

use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
pub mod restore;

pub const LOADER_DIR: &str = "tools/il2cpp/bridge/loader";
pub const LOADER_DIST: &str = "tools/il2cpp/bridge/loader/dist";
const PROXY_NAME: &str = "d3dcompiler_47.dll";
const ORIGINAL_NAME: &str = "d3dcompiler_47_orig.dll";
const BRIDGE_NAME: &str = "il2cpp_bridge.dll";
const STATE_NAME: &str = "install.state.json";
const STATE_LIMIT: u64 = 64 * 1024;
const FILE_LIMIT: u64 = 128 * 1024 * 1024;
const BACKUP_LIMIT: u64 = 64 * 1024 * 1024;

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

fn clean_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    text.to_owned()
}

fn hex64(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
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

fn digest(path: &Path) -> Result<(u64, String)> {
    let mut input = File::open(path)?;
    let mut hash = Sha256::new();
    let size = io::copy(&mut input, &mut hash)?;
    Ok((size, format!("{:x}", hash.finalize())))
}

fn hash_source(path: &Path) -> Result<(String, u64)> {
    let meta = source_metadata(path)?;
    let (size, hash) = digest(path)?;
    ensure!(size == meta.len(), "来源文件在读取期间已变化");
    Ok((hash, size))
}

fn hash_game_file(path: &Path, expected: bool) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            ensure!(!expected, "缺少文件 {}", path.display());
            return Ok(None);
        }
        result => {
            result?;
        }
    }
    let meta = plain_metadata(path, false)?;
    ensure!(
        meta.len() <= FILE_LIMIT,
        "文件超过大小上限 {}",
        path.display()
    );
    Ok(Some(digest(path)?.1))
}

fn read_state(path: &Path) -> Result<Option<Value>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(read_record(path)?.0))
}

fn read_record(path: &Path) -> Result<(Value, String)> {
    let meta = plain_metadata(path, false)?;
    ensure!(meta.len() <= STATE_LIMIT, "安装记录超过 64 KiB");
    let mut data = Vec::new();
    File::open(path)?
        .take(STATE_LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= STATE_LIMIT, "安装记录超过 64 KiB");
    let state: Value = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .context("安装记录无法读取")?;
    ensure!(state.is_object(), "安装记录必须是对象");
    Ok((state, format!("{:x}", Sha256::digest(&data))))
}

fn state_field(state: &Value, key: &str) -> Result<String> {
    let value = state[key]
        .as_str()
        .with_context(|| format!("安装记录缺少 {key}"))?;
    hex64(value).with_context(|| format!("安装记录中的 {key} 不是完整 SHA-256"))
}

fn record_values(state: &Value) -> Result<Record> {
    let game_dir = state["gameDir"].as_str().context("安装记录缺少 gameDir")?;
    Ok(Record {
        game_dir: PathBuf::from(game_dir),
        proxy_sha: state_field(state, "proxySha256")?,
        original_sha: state_field(state, "originalSha256")?,
        bridge_sha: state_field(state, "bridgeSha256")?,
        installed_at: state["installedAt"].as_str().map(str::to_owned),
    })
}

struct Record {
    game_dir: PathBuf,
    proxy_sha: String,
    original_sha: String,
    bridge_sha: String,
    installed_at: Option<String>,
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.canonicalize().ok() == b.canonicalize().ok()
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

#[cfg(not(windows))]
fn require_closed() -> Result<()> {
    bail!("客户端桥仅支持 Windows")
}

fn now_rfc3339() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = seconds.div_euclid(86_400);
    let secs = seconds.rem_euclid(86_400);
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    let (h, min, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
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
fn replace_file(_: &Path, _: &Path) -> Result<()> {
    bail!("客户端桥仅支持 Windows")
}

fn persist_temp(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("目标缺少上级目录")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn replace_with_source(source: &Path, target: &Path, expected: &str) -> Result<()> {
    let parent = target.parent().context("目标缺少上级目录")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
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
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "暂存副本摘要不符"
    );
    let temp = file.into_temp_path();
    if target.try_exists()? {
        replace_file(target, &temp)?;
    } else {
        fs::rename(&temp, target)?;
    }
    temp.keep().ok();
    Ok(())
}

fn backup_name(hash: &str) -> String {
    format!(
        "d3dcompiler_47.{}.original.dll",
        &hash[..12.min(hash.len())]
    )
}

fn write_backup(dir: &Path, source: &Path, original_sha: &str) -> Result<PathBuf> {
    source_metadata(source)?;
    fs::create_dir_all(dir)?;
    let backup = dir.join(backup_name(original_sha));
    match fs::symlink_metadata(&backup) {
        Ok(_) => {
            let meta = source_metadata(&backup)?;
            ensure!(meta.len() <= BACKUP_LIMIT, "备份文件过大");
            ensure!(
                digest(&backup)?.1 == original_sha,
                "已有备份与原始 DLL 摘要不符"
            );
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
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
            ensure!(
                format!("{:x}", hash.finalize()) == original_sha,
                "备份时原始 DLL 已变化"
            );
            file.persist(&backup).map_err(|e| e.error)?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(backup)
}

fn check_sources(bridge_dll: &Path, proxy_dll: &Path) -> Result<(String, String)> {
    let bridge_dll = std::path::absolute(bridge_dll)?;
    let proxy_dll = std::path::absolute(proxy_dll)?;
    let (proxy_sha, proxy_size) = hash_source(&proxy_dll)?;
    ensure!(proxy_size > 0, "代理 DLL 为空");
    let (bridge_sha, bridge_size) = hash_source(&bridge_dll)?;
    ensure!(bridge_size > 0, "客户端桥 DLL 为空");
    ensure!(proxy_sha != bridge_sha, "代理 DLL 与客户端桥 DLL 不能相同");
    Ok((proxy_sha, bridge_sha))
}

fn state_object(existing: Option<&Value>) -> Map<String, Value> {
    existing
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// 将代理加载器和客户端桥 DLL 安装到已确认关闭的客户端目录。
#[cfg(windows)]
fn safe_install_facts(game: &Path, bridge: &Path) -> (Option<String>, Option<u64>) {
    let version = (|| -> Result<String> {
        let file = game.join("Arknights_Data/globalgamemanagers");
        let meta = plain_metadata(&file, false)?;
        ensure!(meta.len() <= 16 << 20, "client version metadata too large");
        let bytes = fs::read(file)?;
        let prefix = b"\x01\x00\x01\x01\x01\x00\x00\x00";
        let mut versions = std::collections::BTreeSet::new();
        for (offset, window) in bytes.windows(prefix.len()).enumerate() {
            if window != prefix {
                continue;
            }
            let at = offset + prefix.len();
            let Some(header) = bytes.get(at..at + 4) else {
                continue;
            };
            let n = usize::from(header[0]);
            if !(5..=16).contains(&n) || header[1..] != [0, 0, 0] {
                continue;
            }
            let Some(value) = bytes.get(at + 4..at + 4 + n) else {
                continue;
            };
            let Ok(value) = std::str::from_utf8(value) else {
                continue;
            };
            let parts: Vec<_> = value.split('.').collect();
            if parts.len() != 3
                || parts.iter().zip([3, 3, 5]).any(|(part, max)| {
                    part.is_empty() || part.len() > max || !part.bytes().all(|b| b.is_ascii_digit())
                })
            {
                continue;
            }
            let mut end = at + 4 + n;
            while bytes.get(end) == Some(&0) {
                end += 1;
            }
            if bytes.get(end..end + 4) == Some(&[1, 0, 0, 0]) {
                versions.insert(value.to_owned());
            }
        }
        ensure!(
            versions.len() == 1,
            "client version is not uniquely verified"
        );
        Ok(versions.into_iter().next().unwrap())
    })()
    .ok();
    let capability = (|| -> Result<u64> {
        let path = std::path::absolute(bridge)?;
        source_metadata(&path)?;
        let bytes = fs::read(path)?;
        let marker = b"DTNEXT_SAFE_OBSERVATION_V1";
        ensure!(
            bytes.windows(marker.len()).any(|row| row == marker),
            "bridge has no safe observation capability marker"
        );
        Ok(1)
    })()
    .ok();
    (version, capability)
}
#[cfg(windows)]
fn set_safe_facts(object: &mut Map<String, Value>, facts: &(Option<String>, Option<u64>)) {
    object.insert("clientVersion".into(), json!(facts.0));
    object.insert("safeObservationCapability".into(), json!(facts.1));
}
#[cfg(windows)]
fn same_safe_facts(existing: Option<&Value>, facts: &(Option<String>, Option<u64>)) -> bool {
    existing.is_some_and(|state| {
        state.get("clientVersion") == Some(&json!(facts.0))
            && state.get("safeObservationCapability") == Some(&json!(facts.1))
    })
}

pub fn install(
    game_dir: &Path,
    bridge_dll: &Path,
    proxy_dll: &Path,
    state_path: &Path,
) -> Result<Outcome> {
    #[cfg(not(windows))]
    {
        let _ = (game_dir, bridge_dll, proxy_dll, state_path);
        bail!("客户端桥安装仅适用于 Windows")
    }
    #[cfg(windows)]
    {
        let game = game_dir;
        plain_metadata(game, true)?;
        plain_metadata(&game.join("Arknights.exe"), false)
            .with_context(|| format!("游戏目录里没有 Arknights.exe：{}", game.display()))?;
        plain_metadata(&game.join("d3dcompiler_47.dll"), false)
            .with_context(|| format!("游戏目录里没有 d3dcompiler_47.dll：{}", game.display()))?;
        let state_path = std::path::absolute(state_path)?;
        plain_metadata(state_path.parent().context("安装记录缺少上级目录")?, true)?;
        let (proxy_sha, bridge_sha) = check_sources(bridge_dll, proxy_dll)?;
        require_closed()?;

        let existing = read_state(&state_path)?;
        let record = existing.as_ref().map(record_values).transpose()?;
        if let Some(record) = &record {
            ensure!(
                same_path(&record.game_dir, game),
                "客户端目录与安装记录不一致"
            );
        }

        let target = game.join(PROXY_NAME);
        let original = game.join(ORIGINAL_NAME);
        let bridge_target = game.join(BRIDGE_NAME);
        let target_sha = hash_game_file(&target, true)?.unwrap();
        let original_sha = hash_game_file(&original, false)?;
        let bridge_old_sha = hash_game_file(&bridge_target, false)?;
        let backup_dir = state_path.parent().unwrap().join("backup");

        let original_sha = match (&record, original_sha) {
            (Some(record), Some(original_sha)) => {
                ensure!(
                    original_sha == record.original_sha,
                    "原 DLL 副本与安装记录不符"
                );
                ensure!(
                    target_sha == record.proxy_sha
                        || target_sha == proxy_sha
                        || target_sha == record.original_sha,
                    "当前 d3dcompiler_47.dll 不属于此安装记录"
                );
                if let Some(old) = &bridge_old_sha {
                    ensure!(
                        *old == record.bridge_sha || *old == bridge_sha,
                        "桥 DLL 已被其它版本替换，请先恢复"
                    );
                }
                record.original_sha.clone()
            }
            (Some(_), None) => bail!("安装记录缺少原 DLL 备份，无法继续安装"),
            (None, Some(original_sha)) => {
                if target_sha != original_sha && target_sha != proxy_sha {
                    bail!("游戏目录里已有其它代理/orig 组合，请先恢复原文件");
                }
                ensure!(original_sha != proxy_sha, "当前代理与原始 DLL 摘要相同");
                if let Some(old) = &bridge_old_sha {
                    ensure!(
                        old == &bridge_sha,
                        "游戏目录里已有不同的桥 DLL，请先恢复原文件"
                    );
                }
                original_sha
            }
            (None, None) => {
                ensure!(
                    target_sha != proxy_sha,
                    "缺少原始 DLL 副本且目标已是代理，请先恢复原文件"
                );
                let backup = write_backup(&backup_dir, &target, &target_sha)?;
                let _ = backup;
                // 保留和旧脚本一致的 _orig 副本，再替换代理。
                replace_with_source(&target, &original, &target_sha)
                    .context("保存原始 DLL 副本失败")?;
                target_sha.clone()
            }
        };
        ensure!(original_sha != proxy_sha, "代理 DLL 与原文件摘要相同");

        let facts = safe_install_facts(game, bridge_dll);
        let current_state_ready = same_safe_facts(existing.as_ref(), &facts)
            && record.as_ref().is_some_and(|record| {
                record.proxy_sha == proxy_sha
                    && record.original_sha == original_sha
                    && record.bridge_sha == bridge_sha
                    && target_sha == proxy_sha
                    && bridge_old_sha.as_deref() == Some(bridge_sha.as_str())
            });
        let backup = match (&record, &bridge_old_sha) {
            (Some(record), Some(old_sha))
                if record.bridge_sha != bridge_sha && old_sha != &bridge_sha =>
            {
                let backup = game.join(format!(
                    "il2cpp_bridge.before-update.{}.dll",
                    &old_sha[..12]
                ));
                match fs::symlink_metadata(&backup) {
                    Ok(_) => {
                        ensure!(
                            digest(&backup)?.1 == *old_sha,
                            "已有旧桥备份与当前文件摘要不符"
                        );
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        replace_with_source(&bridge_target, &backup, old_sha)
                            .context("备份旧桥 DLL 失败")?;
                    }
                    Err(e) => return Err(e.into()),
                }
                Some(clean_path(&backup))
            }
            _ => None,
        };

        let mut changed = false;
        if target_sha != proxy_sha {
            replace_with_source(proxy_dll, &target, &proxy_sha)?;
            changed = true;
        }
        if hash_game_file(&target, true)?.as_deref() != Some(proxy_sha.as_str()) {
            bail!("代理 DLL 安装后摘要不符");
        }
        if bridge_old_sha.as_deref() != Some(bridge_sha.as_str()) {
            replace_with_source(bridge_dll, &bridge_target, &bridge_sha)?;
            changed = true;
        }
        if hash_game_file(&bridge_target, true)?.as_deref() != Some(bridge_sha.as_str()) {
            bail!("桥 DLL 安装后摘要不符");
        }
        if hash_game_file(&original, true)?.as_deref() != Some(original_sha.as_str()) {
            bail!("原始 DLL 副本摘要不符");
        }

        let now = now_rfc3339();
        let mut object = state_object(existing.as_ref());
        let installed_at = object
            .get("installedAt")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| now.clone());
        object.insert("gameDir".into(), json!(clean_path(game)));
        object.insert("exe".into(), json!(clean_path(&game.join("Arknights.exe"))));
        object.insert("installedAt".into(), json!(installed_at));
        object.insert("proxySha256".into(), json!(proxy_sha));
        object.insert("originalSha256".into(), json!(original_sha));
        object.insert("bridgeSha256".into(), json!(bridge_sha));
        object.insert("updatedAt".into(), json!(now));
        set_safe_facts(&mut object, &facts);
        if let Some(backup) = &backup {
            object.insert("previousBridge".into(), json!(backup));
        }
        if !current_state_ready {
            persist_temp(
                &state_path,
                &serde_json::to_vec_pretty(&Value::Object(object))?,
            )?;
            changed = true;
        }
        Ok(Outcome {
            action: "install",
            game_dir: clean_path(game),
            state_path: clean_path(&state_path),
            proxy_sha256: proxy_sha,
            original_sha256: original_sha,
            bridge_sha256: bridge_sha,
            changed,
            backup,
            installed_at,
            updated_at: now,
        })
    }
}

/// 仅更新已登记安装中的客户端桥 DLL，游戏运行时不会结束进程。
pub fn update(game_dir: &Path, bridge_dll: &Path, state_path: &Path) -> Result<Outcome> {
    #[cfg(not(windows))]
    {
        let _ = (game_dir, bridge_dll, state_path);
        bail!("客户端桥更新仅适用于 Windows")
    }
    #[cfg(windows)]
    {
        let game = game_dir;
        plain_metadata(game, true)?;
        let state_path = std::path::absolute(state_path)?;
        plain_metadata(&state_path, false)
            .context("无法读取已有客户端桥登记，请检查本地文件权限和安装目录")?;
        let existing =
            read_state(&state_path)?.context("未找到已有客户端桥登记，请在客户端页核对安装状态")?;
        let record = record_values(&existing)?;
        ensure!(
            same_path(&record.game_dir, game),
            "客户端目录与安装记录不一致"
        );
        let (bridge_sha, bridge_size) = hash_source(&std::path::absolute(bridge_dll)?)?;
        ensure!(bridge_size > 0, "客户端桥 DLL 为空");
        require_closed()?;

        let target = game.join(PROXY_NAME);
        let original = game.join(ORIGINAL_NAME);
        let bridge_target = game.join(BRIDGE_NAME);
        let target_sha = hash_game_file(&target, true)?.unwrap();
        let original_sha = hash_game_file(&original, true)?.unwrap();
        ensure!(
            target_sha == record.proxy_sha,
            "代理 DLL 与安装记录不符，请先恢复或重新安装"
        );
        ensure!(
            original_sha == record.original_sha,
            "原始 DLL 副本与安装记录不符，请先恢复或重新安装"
        );
        let old_bridge_sha = hash_game_file(&bridge_target, false)?;
        if old_bridge_sha.as_deref() != Some(bridge_sha.as_str()) {
            ensure!(
                old_bridge_sha.as_deref() != Some(record.proxy_sha.as_str())
                    && old_bridge_sha.as_deref() != Some(record.original_sha.as_str()),
                "桥 DLL 路径被其它文件占用"
            );
        }

        let mut changed = false;
        let mut backup = None;
        if old_bridge_sha.as_deref() != Some(bridge_sha.as_str()) {
            if let Some(old_sha) = &old_bridge_sha {
                let path = game.join(format!(
                    "il2cpp_bridge.before-update.{}.dll",
                    &old_sha[..12]
                ));
                match fs::symlink_metadata(&path) {
                    Ok(_) => ensure!(
                        hash_game_file(&path, true)?.as_deref() == Some(old_sha.as_str()),
                        "已有旧桥备份与当前文件摘要不符"
                    ),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        replace_with_source(&bridge_target, &path, old_sha)
                            .context("备份旧桥 DLL 失败")?;
                    }
                    Err(e) => return Err(e.into()),
                }
                backup = Some(clean_path(&path));
            }
            replace_with_source(
                &std::path::absolute(bridge_dll)?,
                &bridge_target,
                &bridge_sha,
            )?;
            changed = true;
        }
        if hash_game_file(&bridge_target, true)?.as_deref() != Some(bridge_sha.as_str()) {
            bail!("桥 DLL 更新后摘要不符");
        }

        let now = now_rfc3339();
        let installed_at = record.installed_at.clone().unwrap_or_else(|| now.clone());
        let facts = safe_install_facts(game, bridge_dll);
        if record.bridge_sha != bridge_sha
            || backup.is_some()
            || changed
            || !same_safe_facts(Some(&existing), &facts)
        {
            let mut object = state_object(Some(&existing));
            object.insert("bridgeSha256".into(), json!(bridge_sha));
            object.insert("updatedAt".into(), json!(now));
            set_safe_facts(&mut object, &facts);
            if let Some(backup) = &backup {
                object.insert("previousBridge".into(), json!(backup));
            }
            persist_temp(
                &state_path,
                &serde_json::to_vec_pretty(&Value::Object(object))?,
            )?;
            changed = true;
        }
        Ok(Outcome {
            action: "update",
            game_dir: clean_path(game),
            state_path: clean_path(&state_path),
            proxy_sha256: record.proxy_sha,
            original_sha256: record.original_sha,
            bridge_sha256: bridge_sha,
            changed,
            backup,
            installed_at,
            updated_at: now,
        })
    }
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
