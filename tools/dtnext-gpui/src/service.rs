use crate::backend::{self, Release};
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, File},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
};

pub(crate) enum ManageScript {
    Query,
    Save,
}

pub struct LocalService {
    process: Child,
    _lease: File,
    pub work: PathBuf,
    pub log: PathBuf,
    pub manage_port: u16,
    pub game_port: u16,
    pub stopping: bool,
    pub writable: bool,
}
impl LocalService {
    pub fn start(
        repo: &Path,
        release: &Release,
        game: u16,
        manage: u16,
        maxed: bool,
        regulation: Option<&Path>,
        writable: bool,
    ) -> Result<Self> {
        let profile = if maxed { "maxed" } else { "normal" };
        Self::start_profile(
            repo, release, game, manage, maxed, profile, regulation, writable,
        )
    }
    fn start_profile(
        repo: &Path,
        release: &Release,
        game: u16,
        manage: u16,
        maxed: bool,
        profile: &str,
        regulation: Option<&Path>,
        writable: bool,
    ) -> Result<Self> {
        ensure!(
            game >= 1024 && manage >= 1024 && game != manage,
            "请输入互不相同的 1024–65535 端口。"
        );
        for port in [game, manage] {
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
                .with_context(|| format!("本机端口 {port} 被占用；没有停止任何外部服务"))?;
        }
        let work = backend::subdirs(
            repo,
            &["run", "native-gpui", "service", &release.id, profile],
        )?;
        let mut opts = fs::OpenOptions::new();
        opts.read(true).write(true).create(true);
        #[cfg(windows)]
        opts.share_mode(0);
        let lease = opts
            .open(work.join("launcher.lock"))
            .context("同一个 GPUI 存档目录已由其他窗口使用")?;
        let run = backend::report_dir(repo, "service")?;
        let config = run.join("server.toml");
        let log = run.join("service.log");
        let root = release
            .package
            .ancestors()
            .nth(4)
            .context("资源发布目录层级不完整")?;
        let path =
            |p: &Path| -> Result<String> { Ok(serde_json::to_string(&crate::path_text(p))?) };
        let account = if maxed {
            format!(
                "version_test_account_dir = {}\n",
                path(&work.join("accounts"))?
            )
        } else {
            String::new()
        };
        let regulation = regulation
            .map(|p| -> Result<String> {
                ensure!(p.is_file(), "请选择卫戍规程 JSON 文件");
                Ok(format!("autochess_regulation_path = {}\n", path(p)?))
            })
            .transpose()?
            .unwrap_or_default();
        let text = format!(
            r#"listen = "127.0.0.1:{game}"
auth_mode = "single"
server_uid = "1"
dev_secret = "1"
major_version = "446"
shards = 1
client_lua_console = true
log_dir = "state/logs"
config_path = "state/config.redb"
social_path = "state/social.redb"
pay_orders_path = "state/pay-orders.json"
mail_path = "state/mails.json"
{account}
{regulation}
[resource_update]
root = {root}
required = true
on_start = false
[asset_distribution]
platform = "windows"
region = "cn"
mode = "current"
[manage]
listen = "127.0.0.1:{manage}"
readonly = {readonly}
token_file = "state/admin-token"
health_public = true
"#,
            root = path(root)?,
            readonly = !writable
        );
        fs::write(&config, text)?;
        let mut command =
            backend::app_command(repo, "target/debug/dtnext.exe", &["tmp", "gpui-build"])?;
        let output = File::create(&log)?;
        let process = command
            .current_dir(&work)
            .arg("--config")
            .arg(config)
            .arg("--resource-release")
            .arg(&release.id)
            .arg("--launcher-stdin")
            .stdin(Stdio::piped())
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
            .context("启动本机 DTNext 服务")?;
        Ok(Self {
            process,
            _lease: lease,
            work,
            log,
            manage_port: manage,
            game_port: game,
            stopping: false,
            writable,
        })
    }
    pub(crate) fn manage_command(
        &self,
        repo: &Path,
        script: ManageScript,
        kind: &str,
    ) -> Result<Command> {
        let name = match script {
            ManageScript::Query => "gpui/manage-query.ps1",
            ManageScript::Save => "gpui/save-action.ps1",
        };
        let mut cmd = backend::desktop_script(repo, name)?;
        cmd.args(["-Kind", kind, "-ServiceId"])
            .arg(self.id().to_string())
            .arg("-ManagePort")
            .arg(self.manage_port.to_string())
            .arg("-ServiceWork")
            .arg(crate::path_text(&self.work));
        Ok(cmd)
    }

    pub fn id(&self) -> u32 {
        self.process.id()
    }
    pub fn status(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.process.try_wait()
    }
    pub fn stop(&mut self) {
        self.stopping = true;
        drop(self.process.stdin.take());
    }
}
impl Drop for LocalService {
    fn drop(&mut self) {
        self.stop();
    }
}
