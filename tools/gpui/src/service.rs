mod discovery;
mod import;
mod startup;

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

use crate::{backend, job, library::Library, native::os, path_text};

pub use discovery::discover;
pub use import::import_channel;
pub(crate) use import::import_new_slot;
pub use startup::start;

#[derive(Clone, Debug)]
pub struct Service {
    pub pid: u32,
    pub game: u16,
    pub manage: u16,
    pub slot: String,
    pub release: String,
    pub log: PathBuf,
    work: Option<PathBuf>,
    _import_parent: Option<std::sync::Arc<std::process::ChildStdin>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Backup {
    pub id: String,
    pub label: String,
    #[serde(rename = "createdAt")]
    pub created: i64,
}

impl Service {
    pub fn managed(&self) -> bool {
        self.work.is_some()
    }

    pub(crate) fn managed_work(&self) -> Result<&Path> {
        let work = self.work.as_deref().context("非托管服务需要输入管理令牌")?;
        self.receipt()?;
        Ok(work)
    }

    fn receipt(&self) -> Result<Vec<u8>> {
        let run = self.log.parent().context("没有桌面托管记录")?;
        let marker = run.join("host.json");
        ensure!(os::plain(&marker), "托管凭据位置已变化");
        let bytes = backend::read_limit(&marker, 2048)?;
        let record: Value = dtnext_json::from_slice(&bytes)?;
        ensure!(
            record["schema"] == 1
                && record["pid"] == self.pid
                && record["slot"] == self.slot
                && record["release"] == self.release
                && record["run"].as_str() == run.file_name().and_then(|s| s.to_str())
                && !run.join("stop.request").try_exists()?
                && !run.join("stopped.json").try_exists()?,
            "实例已变化或正在停服，请刷新"
        );
        Ok(bytes)
    }

    pub fn stop(&self) -> Result<()> {
        let work = self.work.as_ref().context("仅能停止本机桌面托管的服务")?;
        let receipt = self.receipt()?;
        let run = self.log.parent().context("没有托管目录")?;
        // 服务端逐字节核对身份，写完分片快照后才出具同一份回执。
        let mut request = tempfile::NamedTempFile::new_in(run)?;
        request.write_all(&receipt)?;
        request.as_file().sync_all()?;
        request
            .persist_noclobber(run.join("stop.request"))
            .map_err(|err| err.error)?;
        let started = Instant::now();
        loop {
            if File::open(work.join("host.lock")).is_ok() {
                ensure!(
                    backend::read_limit(&run.join("stopped.json"), 2048)
                        .is_ok_and(|data| data == receipt),
                    "未收到正常停服回执，请检查服务日志"
                );
                return Ok(());
            }
            ensure!(
                started.elapsed() < Duration::from_secs(60),
                "停服请求已发送，等待保存回执超时"
            );
            sleep(Duration::from_millis(200));
        }
    }

    pub fn launch(&self, repo: &Path, library: &Library, game_dir: &str) -> Result<()> {
        let release = library
            .releases
            .iter()
            .find(|r| r.id == self.release)
            .context("当前实例的资源版本不在资源库中")?;
        self.request(
            repo,
            "client-action",
            &[
                "-Action",
                "private",
                "-GameDir",
                game_dir,
                "-Port",
                &self.game.to_string(),
                "-ClientVersion",
                &release.client,
                "-ResourceVersion",
                &release.version,
                "-ServiceLog",
                &path_text(&self.log),
            ],
        )?;
        Ok(())
    }

    fn request(&self, repo: &Path, operation: &str, options: &[&str]) -> Result<Value> {
        let work = self.work.as_ref().context("请选择本机托管服务")?;
        self.receipt()?;
        let pid = self.pid.to_string();
        let port = self.manage.to_string();
        let game = self.game.to_string();
        let dir = path_text(work);
        let mut args = vec![
            "-ServiceId",
            &pid,
            "-ManagePort",
            &port,
            "-GamePort",
            &game,
            "-ServiceWork",
            &dir,
        ];
        args.extend_from_slice(options);
        job(repo, operation, &args)
    }

    fn backup_list(&self, repo: &Path) -> Result<Value> {
        self.request(repo, "manage-query", &["-Kind", "backups", "-Key", "1"])
    }

    pub fn backups(&self, repo: &Path) -> Result<Vec<Backup>> {
        let mut list = self.backup_list(repo)?;
        Ok(serde_json::from_value(list["entries"].take())?)
    }

    pub fn backup(&self, repo: &Path) -> Result<()> {
        let list = self.backup_list(repo)?;
        let id = list["nextId"].as_str().context("缺少备份编号")?;
        let hash = list["currentPackageHash"]
            .as_str()
            .context("缺少内容包指纹")?;
        let response = self.request(
            repo,
            "save-action",
            &[
                "-Kind",
                "backup-create",
                "-Key",
                "1",
                "-BackupId",
                id,
                "-PackageHash",
                hash,
            ],
        )?;
        ensure!(
            response["backup"]["id"] == id,
            "备份回执异常，请刷新列表确认"
        );
        Ok(())
    }
}
