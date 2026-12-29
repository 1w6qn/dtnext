mod discovery;
mod import;
mod management;
mod startup;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;

use crate::{job, library::Release, path_text};
pub(crate) use discovery::Listener;
use management::Management;

pub use discovery::discover;
pub use import::import_channel;
pub(crate) use import::import_new_slot;
pub(crate) use startup::{GameClient, Running, StartRequest};

pub(crate) const DEFAULT_GAME_PORT: u16 = 8080;
pub(crate) const DEFAULT_MANAGE_PORT: u16 = 8081;

#[derive(Clone, Debug)]
pub struct Service {
    pub pid: u32,
    pub game: u16,
    pub manage: u16,
    pub slot: String,
    pub release: String,
    pub log: PathBuf,
    management: Option<Arc<Management>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Backup {
    pub id: String,
    pub label: String,
    #[serde(rename = "createdAt")]
    pub created: i64,
}

impl Service {
    fn launch(&self, repo: &Path, release: &Release, game_dir: &str) -> Result<()> {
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
        let work = self.checked_work("请选择本机托管服务")?;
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
