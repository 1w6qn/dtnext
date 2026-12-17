use anyhow::Result;
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Loader,
    Capture,
}

/// 根据本仓库的安装记录恢复客户端原文件。默认仅检查，保留备份与配置。
#[derive(Parser)]
#[command(bin_name = "cargo xtask client-restore", no_binary_name = true)]
struct Options {
    component: Kind,
    /// 必须与安装记录一致的本机绝对路径
    #[arg(long)]
    game_dir: PathBuf,
    /// 正常退出游戏和启动器后，确认执行恢复
    #[arg(long)]
    apply: bool,
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = Options::parse_from(args);
    #[cfg(windows)]
    return windows::restore(options);
    #[cfg(not(windows))]
    {
        let _ = options;
        anyhow::bail!("客户端文件恢复仅适用于 Windows")
    }
}

#[cfg(windows)]
mod windows {
    use super::{Kind, Options};
    use crate::artifacts::digest;
    use anyhow::{Context, Result, bail, ensure};
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::{
        env,
        fs::{self, File, Metadata},
        io::{self, Read},
        os::windows::{
            ffi::OsStrExt,
            fs::MetadataExt,
            io::{FromRawHandle, OwnedHandle},
        },
        path::{Component, Path, PathBuf},
        ptr::null,
    };
    use tempfile::NamedTempFile;
    use windows_sys::Win32::{
        Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, ReplaceFileW},
        System::Diagnostics::ToolHelp::*,
    };

    fn require_closed() -> Result<()> {
        // 只枚举进程名，不结束进程，也不依赖外部命令的语言设置。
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

    fn metadata(path: &Path, directory: bool) -> Result<Metadata> {
        ensure!(
            matches!(
                path.as_os_str().as_encoded_bytes(),
                [b'D'..=b'Z' | b'd'..=b'z', b':', b'\\' | b'/', ..]
            ) && !path.components().any(|c| c == Component::ParentDir),
            "只接受非 C 盘的本机绝对路径，且不能包含上级目录"
        );
        for part in path.ancestors().skip(1) {
            let meta = fs::symlink_metadata(part)?;
            ensure!(
                meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "路径包含非常规目录 {}",
                part.display()
            );
        }
        let meta = fs::symlink_metadata(path)?;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                && if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                },
            "不是预期的普通文件或目录 {}",
            path.display()
        );
        Ok(meta)
    }

    fn hash(path: &Path) -> Result<String> {
        metadata(path, false)?;
        Ok(digest(path)?.1)
    }

    fn if_present(path: &Path, expected: &str) -> Result<bool> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            result => {
                result?;
            }
        }
        ensure!(
            hash(path)? == expected,
            "文件已变化，保留 {}",
            path.display()
        );
        Ok(true)
    }

    fn backup(dir: &Path, expected: &str) -> Result<PathBuf> {
        metadata(dir, true)?;
        let mut paths = fs::read_dir(dir)?
            .map(|r| r.map(|e| e.path()))
            .collect::<io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase();
            if name.starts_with("d3dcompiler_47.")
                && name.ends_with(".original.dll")
                && hash(&path)? == expected
            {
                return Ok(path);
            }
        }
        bail!("未找到与安装记录 SHA-256 一致的原文件备份")
    }

    fn replace(target: &Path, pending: &Path) -> Result<()> {
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let target = wide(target);
        let pending = wide(pending);
        if unsafe { ReplaceFileW(target.as_ptr(), pending.as_ptr(), null(), 0, null(), null()) }
            == 0
        {
            return Err(io::Error::last_os_error()).context("替换原文件失败，保留备份和安装记录");
        }
        Ok(())
    }

    pub(super) fn restore(opts: Options) -> Result<()> {
        let root = env::current_dir()?
            .join("tools/il2cpp/bridge")
            .join(match opts.component {
                Kind::Loader => "loader",
                Kind::Capture => "capture",
            });
        let record = root.join("install.state.json");
        const LIMIT: u64 = 64 * 1024;
        metadata(&record, false).context("安装记录不可用")?;
        let mut data = Vec::new();
        File::open(&record)?
            .take(LIMIT + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= LIMIT, "安装记录超过 64 KiB");
        let record_hash = format!("{:x}", Sha256::digest(&data));
        let state: Value =
            serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))?;
        let registered = Path::new(state["gameDir"].as_str().context("记录缺少 gameDir")?);
        let game = &opts.game_dir;
        metadata(registered, true)?;
        metadata(game, true)?;
        ensure!(
            game.canonicalize()? == registered.canonicalize()?,
            "客户端目录与安装记录不一致"
        );
        let recorded = |key: &str| {
            state[key]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase)
                .with_context(|| format!("记录缺少有效的 {key}"))
        };
        let original = recorded("originalSha256")?;
        let proxy = recorded("proxySha256")?;
        let target = game.join("d3dcompiler_47.dll");
        let current = hash(&target)?;
        ensure!(
            original != proxy && (current == original || current == proxy),
            "当前文件不属于此安装记录，已停止"
        );
        let copy = game.join("d3dcompiler_47_orig.dll");
        let mut cleanup = Vec::new();
        if matches!(opts.component, Kind::Loader) {
            let bridge = game.join("il2cpp_bridge.dll");
            let expected = recorded("bridgeSha256")?;
            if if_present(&bridge, &expected)? {
                cleanup.push((bridge, expected));
            }
        }
        let source = if if_present(&copy, &original)? {
            cleanup.push((copy.clone(), original.clone()));
            Some(copy)
        } else if current != original {
            Some(backup(&root.join("backup"), &original)?)
        } else {
            None
        };
        println!("{}  原始 SHA-256 {original}", target.display());
        if current == original {
            println!("原文件已经恢复");
        } else {
            println!("将从 {} 恢复", source.as_ref().unwrap().display());
        }
        for (path, _) in &cleanup {
            println!("恢复后移除 {}", path.display());
        }
        println!("最后移除安装记录 {}", record.display());
        if !opts.apply {
            println!("仅检查，未写入。确认恢复请加 --apply。");
            return Ok(());
        }
        require_closed()?;
        let pending = if current != original {
            let mut file = NamedTempFile::new_in(game)?;
            io::copy(
                &mut File::open(source.context("缺少原文件")?)?,
                file.as_file_mut(),
            )?;
            file.as_file().sync_all()?;
            let path = file.into_temp_path();
            ensure!(hash(&path)? == original, "原文件备份已变化");
            Some(path)
        } else {
            None
        };
        require_closed()?;
        ensure!(
            hash(&record)? == record_hash && hash(&target)? == current,
            "恢复前文件或安装记录已变化"
        );
        for (path, expected) in &cleanup {
            ensure!(
                hash(path)? == *expected,
                "恢复前文件已变化 {}",
                path.display()
            );
        }
        if let Some(pending) = pending {
            replace(&target, &pending)?;
        }
        // 可中断后重试。恢复并核验原文件后才清理副本，安装记录始终最后删除。
        ensure!(
            hash(&target)? == original,
            "恢复后的原文件摘要不符，保留记录"
        );
        for (path, expected) in cleanup {
            ensure!(
                hash(&record)? == record_hash && hash(&path)? == expected,
                "文件已变化，保留安装记录"
            );
            fs::remove_file(path)?;
        }
        ensure!(hash(&record)? == record_hash, "安装记录已变化，未删除");
        fs::remove_file(record)?;
        println!("已恢复原文件，备份与配置保留。");
        Ok(())
    }
}
