use crate::backend::{self, Release};
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, File},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    process::{Child, ExitStatus, Stdio},
};

pub struct LocalService {
    process: Child,
    _lease: File,
    pub work: PathBuf,
    pub log: PathBuf,
    pub manage_port: u16,
    pub stopping: bool,
}
impl LocalService {
    pub fn start(
        repo: &Path,
        release: &Release,
        game: u16,
        manage: u16,
        maxed: bool,
    ) -> Result<Self> {
        ensure!(
            game >= 1024 && manage >= 1024 && game != manage,
            "请输入互不相同的 1024–65535 端口。"
        );
        for port in [game, manage] {
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
                .with_context(|| format!("本机端口 {port} 被占用；没有停止任何外部服务"))?;
        }
        let profile = if maxed { "maxed" } else { "normal" };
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
readonly = true
token_file = "state/admin-token"
health_public = true
"#,
            root = path(root)?
        );
        fs::write(&config, text)?;
        let mut command = backend::app_command(repo, "target/debug/dtnext.exe")?;
        let output = File::create(&log)?;
        let scratch = backend::subdirs(repo, &["tmp", "gpui-build"])?;
        backend::scratch_environment(&mut command, &scratch);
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
            stopping: false,
        })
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        net::TcpStream,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires a locally staged DTNext release and server executable"]
    fn starts_and_stops_the_local_server() {
        let repo = crate::find_repo().expect("repo");
        let root = repo
            .join("data/resources")
            .canonicalize()
            .expect("resource root");
        let index = backend::releases(&root).expect("release index");
        let release = &index.all[index.selected];
        let a = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve port");
        let b = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve port");
        let (game, manage) = (
            a.local_addr().unwrap().port(),
            b.local_addr().unwrap().port(),
        );
        drop((a, b));
        let mut server =
            LocalService::start(&repo, release, game, manage, false).expect("start local server");
        let start = Instant::now();
        while ![game, manage]
            .into_iter()
            .all(|p| TcpStream::connect((Ipv4Addr::LOCALHOST, p)).is_ok())
        {
            assert!(
                start.elapsed() < Duration::from_secs(50),
                "server startup timed out: {:?}",
                server.log
            );
            assert!(
                server.status().expect("read status").is_none(),
                "unexpected exit: {:?}",
                server.log
            );
            thread::sleep(Duration::from_millis(250));
        }
        let output = backend::command(Path::new("pwsh.exe"), &repo)
            .args(["-NoLogo", "-NoProfile", "-File"])
            .arg(crate::path_text(
                &repo.join("scripts/gpui-desktop-read.ps1"),
            ))
            .args([
                "-Kind",
                "overview",
                "-ServiceId",
                &server.id().to_string(),
                "-ManagePort",
                &manage.to_string(),
            ])
            .arg("-ServiceWork")
            .arg(crate::path_text(&server.work))
            .output()
            .expect("run read-only query");
        assert!(
            output.status.success(),
            "overview query failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let overview: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("overview JSON");
        assert!(
            overview.get("players").is_some(),
            "expected overview counters"
        );
        server.stop();
        let start = Instant::now();
        loop {
            if let Some(status) = server.status().expect("read status") {
                assert!(
                    status.success(),
                    "server could not stop cleanly: {:?}",
                    server.log
                );
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "graceful stop timed out: {:?}",
                server.log
            );
            thread::sleep(Duration::from_millis(200));
        }
    }
}
