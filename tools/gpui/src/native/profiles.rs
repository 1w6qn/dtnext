#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Args, os};
use crate::{backend, path_text, service};

pub(super) fn no_links(path: &Path) -> Result<()> {
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {
                ensure!(os::plain(parent), "路径经过重解析点：{}", path_text(path));
                return Ok(());
            }
        }
    }
    anyhow::bail!("找不到本机目录：{}", path_text(path))
}

fn stopped() -> Result<()> {
    ensure!(
        os::processes("dtnext").is_empty() && os::processes("Arknights").is_empty(),
        "请退出游戏并停止所有 DTNext 服务，再迁移旧存档。未改动旧存档。"
    );
    Ok(())
}

fn reserve(source: &Path, dest: &Path, files: &mut Vec<(File, PathBuf)>) -> Result<()> {
    ensure!(os::plain(source), "存档数据包含重解析点，拒绝迁移。");
    fs::create_dir(dest)?;
    for item in fs::read_dir(source)? {
        let item = item?;
        let path = item.path();
        ensure!(os::plain(&path), "存档数据包含重解析点，拒绝迁移。");
        if item.file_name().eq_ignore_ascii_case("admin-token") {
            continue;
        }
        let out = dest.join(item.file_name());
        if item.file_type()?.is_dir() {
            reserve(&path, &out, files)?;
        } else {
            let mut input = OpenOptions::new();
            input.read(true);
            #[cfg(windows)]
            input.share_mode(1); // FILE_SHARE_READ，直到发布完成都禁止写入和删除。
            files.push((input.open(&path).context("旧存档正在使用或不可读")?, out));
        }
    }
    Ok(())
}

pub(super) fn run(_op: &str, args: &Args) -> Result<Value> {
    let auto = args.flag("Auto");
    let initialize = args.flag("InitializeEmpty");
    let maxed = args.flag("Maxed");
    let mode = if maxed { "maxed" } else { "normal" };
    let kind = args.get("SourceKind");
    let release = args.get("ReleaseId");
    ensure!(
        (auto && kind.is_none() && release.is_none())
            || (!auto
                && !initialize
                && matches!(kind, Some("gpui" | "legacy"))
                && release.is_some_and(backend::hex64)),
        "请指定自动迁移，或选择要迁移的旧存档。"
    );
    ensure!(
        args.get("FixtureSource").is_none() && args.get("FixtureDestination").is_none(),
        "桌面迁移仅支持本仓库的旧存档。"
    );
    let repo = args.repo();
    let legacy = repo.join("run/native-gui");
    let parent = repo.join("run/native-gpui/service/shared");
    let target = parent.join(mode);
    no_links(&legacy)?;
    no_links(&target)?;
    // 与旧版桌面共用命名互斥锁，哈希输入须去除 Windows 扩展路径前缀。
    let digest = Sha256::digest(path_text(&legacy).to_uppercase().replace('/', "\\"));
    let _lease = os::mutex(&format!(r"Local\DoctorateNext.Desktop.{digest:X}"), 0)
        .context("请先退出旧版桌面控制台或等待另一个存档迁移结束。")?;
    if target.try_exists()? {
        ensure!(
            initialize && target.is_dir(),
            "这个共用存档槽已经存在，不会覆盖或合并。"
        );
        return Ok(Value::Null);
    }

    let mut candidates = service::old_saves(repo, maxed)?
        .into_iter()
        .filter(|item| auto || (kind == Some(item.kind) && release == Some(item.release.as_str())));
    let source = candidates.next();
    ensure!(
        candidates.next().is_none(),
        "发现多个旧存档。请退出游戏、停服，在「服务端」页选择要迁移的存档。不会合并。"
    );
    ensure!(source.is_some() || initialize, "未发现可迁移的旧存档。");

    let mut files = Vec::new();
    let mut _old_lease = None;
    fs::create_dir_all(&parent)?;
    no_links(&parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".profile-copy-")
        .tempdir_in(&parent)?;
    if let Some(save) = &source {
        stopped()?;
        let lock = save.folder.join("launcher.lock");
        no_links(&lock)?;
        if lock.try_exists()? {
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            options.share_mode(0);
            _old_lease = Some(options.open(lock).context("旧存档正由另一个窗口使用")?);
        }
        let state = save.folder.join("state");
        no_links(&state)?;
        if !maxed || state.try_exists()? {
            reserve(&state, &stage.path().join("state"), &mut files)?;
        }
        if maxed {
            reserve(
                &save.folder.join("accounts").join(&save.release),
                &stage.path().join("accounts"),
                &mut files,
            )?;
        }
        for (input, path) in &mut files {
            let mut output = OpenOptions::new();
            output.create_new(true).write(true);
            #[cfg(windows)]
            output.share_mode(0);
            let mut out = output.open(path)?;
            io::copy(input, &mut out)?;
            out.sync_all()?;
        }
        stopped()?;
    }
    ensure!(
        !target.try_exists()?,
        "这个共用存档槽已经存在，不会覆盖或合并。"
    );
    fs::rename(stage.path(), &target).context("无法发布共用存档，原档未改动")?;
    Ok(json!({
        "release":source.as_ref().map(|s| &s.release), "kind":source.as_ref().map(|s| s.kind),
        "profile":mode, "files":files.len(), "copied":source.is_some()
    }))
}
