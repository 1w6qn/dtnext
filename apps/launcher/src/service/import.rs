use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::startup;
use crate::{
    backend,
    library::{self, Library, Release, Slot},
    native::{Session, official::Snapshot, os},
};

pub fn import_channel(repo: &Path) -> Result<usize> {
    let script = repo.join("scripts/portal/import-channel.ps1");
    ensure!(
        script.is_file() && os::plain(&script),
        "未找到本机动态频道导入器"
    );
    let pwsh = ["ProgramW6432", "ProgramFiles"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("PowerShell/7/pwsh.exe"))
        .find(|p| p.is_file() && os::plain(p))
        .context("需要安装 PowerShell 7 才能导入客户端已加载的动态")?;
    let result = backend::command(&pwsh, repo)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-File"])
        .arg(&script)
        .arg("-FetchPublicImages")
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        result.status.success(),
        "未能导入完整公开动态。请确认本机游戏已正常加载频道；原有目录不变。"
    );
    let manifest = backend::read_json(
        &repo.join("data/resource-cache/rhodes-channel/manifest.json"),
        16 * 1024 * 1024,
    )?;
    manifest["posts"]
        .as_array()
        .map(Vec::len)
        .context("导入的动态清单格式无效")
}

pub(crate) fn import_new_slot(
    repo: &Path,
    library: &Library,
    release: &Release,
    name: &str,
    snapshot: &Snapshot,
    preview: &Value,
) -> Result<()> {
    snapshot.check_release(release)?;
    snapshot.verify_receipt(preview, false, false)?;
    let slot = library::draft_official_slot(repo, name, &snapshot.source)?;
    let parent = backend::subdirs(repo, &["run", "native-gpui", "service", "shared"])?;
    ensure!(
        parent == repo.join("run/native-gpui/service/shared"),
        "本地存档目录已重定向"
    );
    let dir = parent.join(&slot.id);
    fs::create_dir(&dir).context("新档目录已存在，未覆盖")?;
    let result = import_candidate(repo, library, &slot, release, snapshot, preview);
    if let Err(err) = result {
        return match discard_import_slot(&dir, &parent, &slot.id) {
            Ok(()) => Err(err),
            Err(cleanup) => Err(err.context(tr_format!(
                "未登记新档；独立候选 {} 未清理：{}",
                "New save not registered. Could not remove temporary save {}: {}",
                slot.id,
                crate::window::error_text(&cleanup)
            ))),
        };
    }
    Ok(())
}

fn import_candidate(
    repo: &Path,
    library: &Library,
    slot: &Slot,
    release: &Release,
    snapshot: &Snapshot,
    preview: &Value,
) -> Result<()> {
    let mut candidate_library = library.clone();
    candidate_library.slots.push(slot.clone());
    let service = startup::start_import(repo, &candidate_library, &slot.id, &release.id)?;
    let imported = Session::console(repo, &service, None)
        .and_then(|session| snapshot.create(&session, preview));

    // 导入结果不明时也要先停服。收到落盘回执后才允许登记新档。
    service
        .stop()
        .context("候选服务未确认正常停服，未登记新档")?;
    discard_import_report(repo, &service.log);
    imported?;
    library::register_official_slot(repo, slot.clone())
}

fn discard_import_report(repo: &Path, log: &Path) {
    let Some(run) = log.parent() else {
        return;
    };
    let reports = repo.join("run/native-gpui/reports");
    if run.parent() == Some(reports.as_path())
        && run.canonicalize().is_ok_and(|path| path == run)
        && os::plain(&run.join("provisional-import"))
    {
        let _ = fs::remove_dir_all(run);
    }
}

fn discard_import_slot(dir: &Path, parent: &Path, id: &str) -> Result<()> {
    ensure!(
        dir.parent() == Some(parent)
            && dir.file_name().and_then(|s| s.to_str()) == Some(id)
            && id.starts_with("slot-")
            && dir.canonicalize()? == dir
            && parent.canonicalize()? == parent,
        "候选槽目录不符合清理范围"
    );
    let lock = dir.join("host.lock");
    if lock.try_exists()? {
        ensure!(os::plain(&lock), "候选槽锁位置异常");
        let mut opts = fs::OpenOptions::new();
        opts.read(true).write(true);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut opts, 0);
        let file = opts.open(lock).context("候选服务仍在运行")?;
        file.try_lock().context("候选服务仍持有存档")?;
        drop(file);
    }
    fs::remove_dir_all(dir).context("无法清理未登记的候选槽")
}
