use anyhow::{Context, Result, ensure};

use serde_json::Value;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

fn safe_path(path: &Path) -> bool {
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
    let bytes = read_limit(path, limit).with_context(|| format!("无法读取 {}", path.display()))?;
    Ok(
        dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .context("JSON 文件无效")?,
    )
}
pub fn command(program: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(cwd);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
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
pub fn report_dir(repo: &Path, stem: &str) -> Result<PathBuf> {
    let parent = subdirs(repo, &["run", "native-gpui", "reports"])?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = parent.join(format!("{stem}-{stamp}-{}", std::process::id()));
    fs::create_dir(&root)?;
    Ok(root)
}

pub fn scratch_environment(cmd: &mut Command, dir: &Path) {
    for name in ["TEMP", "TMP", "TMPDIR"] {
        cmd.env(name, crate::path_text(dir));
    }
    cmd.env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONUTF8", "1");
}

pub(crate) fn desktop_script(repo: &Path, script: &str) -> Result<Command> {
    let scratch = subdirs(repo, &["tmp", "gpui-build"])?;
    let mut cmd = if repo.join("build-manifest.json").is_file() || repo.join("DoctorateNext.exe").is_file() {
        let runtime = repo.join("runtime/pwsh");
        let engine = runtime.join("pwsh.exe");
        ensure!(engine.is_file() && engine.canonicalize()? == engine, "内置运行环境缺失或被重定向，请重新解压桌面包。");
        let mut cmd = command(&engine, repo);
        cmd.env("PSModulePath", crate::path_text(&runtime.join("Modules")))
            .env("PSModuleAnalysisCachePath", crate::path_text(&scratch.join("ps-modules")))
            .env("POWERSHELL_TELEMETRY_OPTOUT", "1")
            .env("POWERSHELL_UPDATECHECK", "Off");
        cmd
    } else {
        command(Path::new("pwsh.exe"), repo)
    };
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
        .arg(crate::path_text(&repo.join("scripts").join(script)));
    scratch_environment(&mut cmd, &scratch);
    Ok(cmd)
}

pub(crate) fn tool_binary(repo: &Path, tool: &str) -> Result<PathBuf> {
    let (group, name, fallback, required): (&str, &str, &str, &[&str]) = match tool {
        "server" => (
            "server",
            "dtnext.exe",
            "target/debug/dtnext.exe",
            &["dtnext.exe", "data-package.exe"],
        ),
        "data-package" => (
            "server",
            "data-package.exe",
            "target/debug/data-package.exe",
            &["dtnext.exe", "data-package.exe"],
        ),
        "base-plan" => (
            "base-plan",
            "dtnext-base-plan.exe",
            "target/debug/dtnext-base-plan.exe",
            &["dtnext-base-plan.exe"],
        ),
        "battle-plan" => (
            "battle-plan",
            "dtnext-planner.exe",
            "target/debug/dtnext-planner.exe",
            &["dtnext-planner.exe"],
        ),
        _ => anyhow::bail!("无法识别工具类型"),
    };
    let root = repo.join("run/native-gpui/tool-versions");
    let pointer = root.join("active").join(format!("{group}.json"));
    match pointer.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(repo.join(fallback)),
        Err(e) => return Err(e.into()),
        Ok(meta) => ensure!(meta.file_type().is_file(), "构建选择记录不是普通文件"),
    }
    let root = root.canonicalize()?;
    let active = pointer.canonicalize()?;
    ensure!(
        root.starts_with(repo) && active.starts_with(&root),
        "构建选择记录不属于此仓库"
    );
    let choice = read_json(&active, 16 * 1024)?;
    let id = choice["buildId"]
        .as_str()
        .filter(|id| hex64(id))
        .context("构建指纹无效")?;
    ensure!(
        choice["schema"] == 1 && choice["component"] == group,
        "构建选择记录与组件不匹配"
    );
    let expected = root.join("archives").join(group).join(id);
    let directory = expected.canonicalize()?;
    ensure!(directory == expected, "归档目录指向了其他位置");
    let manifest = directory.join("manifest.json").canonicalize()?;
    ensure!(
        manifest == directory.join("manifest.json"),
        "归档清单指向了其他位置"
    );
    let manifest = read_json(&manifest, 64 * 1024)?;
    ensure!(
        manifest["schema"] == 1 && manifest["component"] == group && manifest["buildId"] == id,
        "归档清单与所选构建不匹配"
    );
    let files = manifest["files"].as_array().context("归档缺少文件清单")?;
    ensure!(
        files.len() == required.len(),
        "服务器及配套工具不是完整的一组"
    );
    let mut key = format!("schema=1\ncomponent={group}\n");
    for file in required {
        let mut matches = files.iter().filter(|entry| entry["name"] == *file);
        let item = matches.next().context("归档缺少组件文件")?;
        ensure!(matches.next().is_none(), "归档组件重复");
        let component_id = match *file {
            "dtnext.exe" => "server",
            "data-package.exe" => "data-package",
            "dtnext-base-plan.exe" => "base-plan",
            "dtnext-planner.exe" => "battle-plan",
            _ => anyhow::bail!("归档中存在未识别的工具"),
        };
        ensure!(item["id"] == component_id, "归档组件标识不匹配");
        let artifact = directory.join(file).canonicalize()?;
        ensure!(artifact == directory.join(file), "归档组件指向了其他位置");
        let meta = artifact.metadata()?;
        ensure!(
            meta.is_file() && item["size"].as_u64() == Some(meta.len()),
            "归档组件大小已变更"
        );
        let mut input = fs::File::open(artifact)?;
        let mut digest = Sha256::new();
        std::io::copy(&mut input, &mut digest)?;
        let actual = format!("{:x}", digest.finalize());
        ensure!(
            item["sha256"].as_str() == Some(actual.as_str()),
            "归档组件摘要不匹配"
        );
        key.push_str(&format!("{component_id}={actual}\n"));
    }
    ensure!(
        format!("{:x}", Sha256::digest(key)) == id,
        "归档内容与所选版本指纹不符"
    );
    Ok(directory.join(name))
}

pub(crate) fn tool_command(repo: &Path, tool: &str, scratch: &[&str]) -> Result<Command> {
    let exe = tool_binary(repo, tool)?;
    ensure!(
        exe.is_file(),
        "缺少 {}，请先在「项目维护」构建对应工具。",
        exe.display()
    );
    let mut cmd = command(&exe, repo);
    scratch_environment(&mut cmd, &subdirs(repo, scratch)?);
    Ok(cmd)
}
