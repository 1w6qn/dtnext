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
            ManageScript::Query => "gpui-manage-query.ps1",
            ManageScript::Save => "gpui-save-action.ps1",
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{
        net::TcpStream,
        thread,
        time::{Duration, Instant},
    };

    fn copy_fixture(src: &Path, dst: &Path) {
        fs::create_dir(dst).expect("fresh fixture directory");
        for item in fs::read_dir(src).expect("read fixture directory") {
            use std::os::windows::fs::MetadataExt;
            let item = item.expect("fixture entry");
            if item.file_name() == "admin-token" {
                continue;
            }
            let md = fs::symlink_metadata(item.path()).expect("fixture metadata");
            assert_eq!(md.file_attributes() & 0x400, 0, "fixture reparse point");
            let output = dst.join(item.file_name());
            if md.is_dir() {
                copy_fixture(&item.path(), &output);
            } else if md.is_file() {
                fs::copy(item.path(), output).expect("copy isolated fixture");
            }
        }
    }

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
        let fixture = std::env::var_os("DTNEXT_GPUI_TEST_LEGACY_SAVE").map(PathBuf::from);
        if let Some(fixture) = &fixture {
            let src = fixture.canonicalize().expect("legacy fixture path");
            assert!(src.starts_with(repo.join("tmp")) && src.ends_with("state"));
            let work = backend::subdirs(
                &repo,
                &["run", "native-gpui", "service", &release.id, &smoke_profile],
            )
            .expect("isolated test profile");
            copy_fixture(&src, &work.join("state"));
        }
        let mut server = LocalService::start_profile(
            &repo,
            release,
            game,
            manage,
            false,
            &smoke_profile,
            None,
            fixture.is_some(),
        )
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
        let request = |server: &LocalService, kind: &str, key: Option<&str>, extra: &[&str]| {
            let script = if kind.starts_with("backup-") || kind.starts_with("import-") {
                ManageScript::Save
            } else {
                ManageScript::Query
            };
            let mut cmd = server
                .manage_command(&repo, script, kind)
                .expect("prepare desktop query");
            if let Some(key) = key {
                cmd.args(["-Key", key]);
            }
            cmd.args(extra).output().expect("run desktop query")
        };
        let query =
            |kind: &str, key: Option<&str>, extra: &[&str]| request(&server, kind, key, extra);
        let output = query("overview", None, &[]);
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
            let output = query(kind, key, &[]);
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
            let invalid = query(kind, Some("bad/key"), &[]);
            assert!(
                !invalid.status.success(),
                "{kind} did not reject an invalid identifier"
            );
        }
        let continuity = if fixture.is_some() {
            let reply = |kind: &str, uid: Option<&str>, args: &[&str]| -> serde_json::Value {
                let out = query(kind, uid, args);
                assert!(
                    out.status.success(),
                    "{kind}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                serde_json::from_slice(&out.stdout).expect("backup JSON")
            };
            // The list endpoint reports residents only; restored profiles start cold.
            let fixture_uid =
                std::env::var("DTNEXT_GPUI_TEST_LEGACY_UID").expect("fixture player UID");
            let uid = fixture_uid.as_str();
            let before = reply("player-status", Some(uid), &[]);
            if let Some(source) = std::env::var_os("DTNEXT_GPUI_TEST_IMPORT_FILE") {
                let source = PathBuf::from(source)
                    .canonicalize()
                    .expect("import fixture");
                assert!(source.starts_with(repo.join("tmp")) && source.is_file());
                let path = crate::path_text(&source);
                let existing = reply("import-preview", Some(uid), &["-SaveFile", &path]);
                assert_eq!(existing["existed"], true);
                let new = reply(
                    "import-preview",
                    Some("gpui-fresh-save-test"),
                    &["-SaveFile", &path],
                );
                assert_eq!(new["existed"], false);
                assert_eq!(new["sourceHash"], existing["sourceHash"]);
                let invalid = query(
                    "import-create",
                    Some("gpui-fresh-save-test"),
                    &["-SaveFile", &path, "-SourceHash", &"0".repeat(64)],
                );
                assert!(!invalid.status.success());
                assert!(String::from_utf8_lossy(&invalid.stderr).contains("源存档已改变"));
                if std::env::var_os("DTNEXT_GPUI_TEST_MUTATIONS").is_some() {
                    let target = "gpui-fresh-save-test";
                    let source_hash = new["sourceHash"].as_str().expect("source hash");
                    let created = reply(
                        "import-create",
                        Some(target),
                        &["-SaveFile", &path, "-SourceHash", source_hash],
                    );
                    assert_eq!(created["applied"], true);
                    let initial = reply("player-status", Some(target), &[])["json"].clone();
                    let mut changed: serde_json::Value =
                        serde_json::from_slice(&fs::read(&source).unwrap()).unwrap();
                    changed["status"]["nickName"] = "GPUI replaced fixture".into();
                    let changed_path = server.work.join("test-replacement.json");
                    fs::write(&changed_path, serde_json::to_vec(&changed).unwrap()).unwrap();
                    let changed_path = crate::path_text(&changed_path);
                    let replacement = reply(
                        "import-preview",
                        Some(target),
                        &["-SaveFile", &changed_path],
                    );
                    let hash = replacement["sourceHash"]
                        .as_str()
                        .expect("replacement hash");
                    assert_eq!(replacement["existed"], true);
                    let applied = reply(
                        "import-replace",
                        Some(target),
                        &["-SaveFile", &changed_path, "-SourceHash", hash],
                    );
                    assert_eq!(applied["applied"], true);
                    let after = reply("player-status", Some(target), &[]);
                    assert_eq!(after["json"]["nickName"], "GPUI replaced fixture");
                    let backups = reply("backups", Some(target), &[]);
                    let backup = backups["entries"][0]["id"]
                        .as_str()
                        .expect("automatic backup");
                    let diff = reply("backup-preview", Some(target), &["-BackupId", backup]);
                    assert_eq!(diff["canRestore"], true);
                    let guard = diff["guard"].as_str().expect("restore guard");
                    let restored = reply(
                        "backup-restore",
                        Some(target),
                        &["-BackupId", backup, "-Guard", guard],
                    );
                    assert_eq!(restored["applied"], true);
                    let original = reply("player-status", Some(target), &[]);
                    assert_eq!(original["json"]["nickName"], initial["nickName"]);
                }
            }
            let list = reply("backups", Some(uid), &[]);
            let id = list["nextId"].as_str().expect("backup ID");
            let created = reply("backup-create", Some(uid), &["-BackupId", id]);
            assert_eq!(created["backup"]["id"], id);
            let preview = reply("backup-preview", Some(uid), &["-BackupId", id]);
            assert_eq!(preview["uid"], uid);
            assert_eq!(preview["equal"], true);
            let invalid = query(
                "backup-restore",
                Some(uid),
                &["-BackupId", id, "-Guard", &"a".repeat(64)],
            );
            assert!(!invalid.status.success(), "stale guard must be rejected");
            let deleted = reply("backup-delete", Some(uid), &["-BackupId", id]);
            assert_eq!(deleted["id"], id);
            assert_eq!(
                before["json"],
                reply("player-status", Some(uid), &[])["json"]
            );
            Some((fixture_uid, before))
        } else {
            None
        };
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
        if let Some((uid, before)) = continuity {
            drop(server);
            let mut restarted = LocalService::start_profile(
                &repo,
                release,
                game,
                manage,
                false,
                &smoke_profile,
                None,
                false,
            )
            .expect("restart same copied profile in readonly mode");
            let deadline = Instant::now() + Duration::from_secs(50);
            while TcpStream::connect((Ipv4Addr::LOCALHOST, manage)).is_err() {
                assert!(Instant::now() < deadline, "restart startup timed out");
                thread::sleep(Duration::from_millis(250));
            }
            let output = request(&restarted, "player-status", Some(&uid), &[]);
            assert!(
                output.status.success(),
                "restart: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let after: serde_json::Value =
                serde_json::from_slice(&output.stdout).expect("restart JSON");
            assert_eq!(after["json"], before["json"]);
            let readonly = request(
                &restarted,
                "backup-create",
                Some(&uid),
                &["-BackupId", &"b".repeat(32)],
            );
            assert!(
                !readonly.status.success(),
                "readonly GPUI instance accepted writes"
            );
            restarted.stop();
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if let Some(status) = restarted.status().expect("restart status") {
                    assert!(status.success());
                    break;
                }
                assert!(Instant::now() < deadline, "restart shutdown timed out");
                thread::sleep(Duration::from_millis(200));
            }
        }
    }
}
