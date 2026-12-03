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
        regulation: Option<&Path>,
    ) -> Result<Self> {
        let profile = if maxed { "maxed" } else { "normal" };
        Self::start_profile(repo, release, game, manage, maxed, profile, regulation)
    }
    fn start_profile(
        repo: &Path,
        release: &Release,
        game: u16,
        manage: u16,
        maxed: bool,
        profile: &str,
        regulation: Option<&Path>,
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
        let require_stronghold = std::env::var_os("DTNEXT_GPUI_TEST_RELEASE").is_some();
        let configured_root = std::env::var_os("DTNEXT_GPUI_TEST_RELEASE")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.join("data/resources"));
        let root = configured_root.canonicalize().expect("resource root");
        let index = backend::releases(&root).expect("release index");
        let release = &index.all[index.selected];
        let a = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve port");
        let b = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("reserve port");
        let (game, manage) = (
            a.local_addr().unwrap().port(),
            b.local_addr().unwrap().port(),
        );
        drop((a, b));
        let smoke_profile = format!("smoke-{game}-{manage}-{}", std::process::id());
        let mut server =
            LocalService::start_profile(&repo, release, game, manage, false, &smoke_profile, None)
                .expect("start local server");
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
        let query = |kind: &str, key: Option<&str>| {
            let mut cmd = backend::command(Path::new("pwsh.exe"), &repo);
            backend::scratch_environment(&mut cmd, &repo.join("tmp/gpui-build"));
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(crate::path_text(
                    &repo.join("scripts/gpui-desktop-read.ps1"),
                ))
                .args([
                    "-Kind",
                    kind,
                    "-ServiceId",
                    &server.id().to_string(),
                    "-ManagePort",
                    &manage.to_string(),
                ])
                .arg("-ServiceWork")
                .arg(crate::path_text(&server.work));
            if let Some(key) = key {
                cmd.args(["-Key", key]);
            }
            cmd.output().expect("run read-only query")
        };
        let output = query("overview", None);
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
        for (kind, key) in [
            ("players", None),
            ("stronghold", None),
            ("stronghold", Some("100001")),
        ] {
            let output = query(kind, key);
            if kind == "stronghold" && !require_stronghold && !output.status.success() {
                assert!(
                    String::from_utf8_lossy(&output.stderr).contains("HTTP 503"),
                    "unexpected Stronghold error"
                );
                continue;
            }
            assert!(
                output.status.success(),
                "{kind}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let value: serde_json::Value =
                serde_json::from_slice(&output.stdout).expect("query JSON");
            if kind == "stronghold" {
                assert!(value["rooms"].is_array());
            }
        }
        for kind in [
            "player",
            "stronghold-room",
            "stronghold-player",
            "stronghold",
        ] {
            let invalid = query(kind, Some("bad/key"));
            assert!(
                !invalid.status.success(),
                "{kind} did not reject an invalid identifier"
            );
        }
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
