use std::{
    fs::{self, File},
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;

use crate::{backend, job, library::Library, native::os, path_text};

#[derive(Clone, Debug)]
pub struct Service {
    pub pid: u32,
    pub game: u16,
    pub manage: u16,
    pub slot: String,
    pub release: String,
    pub log: PathBuf,
    work: Option<PathBuf>,
    portal_enabled: bool,
    _import_parent: Option<std::sync::Arc<std::process::ChildStdin>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Backup {
    pub id: String,
    pub label: String,
    #[serde(rename = "createdAt")]
    pub created: i64,
}

pub fn import_channel(repo: &Path) -> Result<usize> {
    let script = repo.join("scripts/import-rhodes-channel.ps1");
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

pub fn discover(repo: &Path) -> Result<Vec<Service>> {
    if os::processes("dtnext").is_empty() {
        return Ok(Vec::new());
    }
    #[derive(Deserialize)]
    struct Listener {
        pid: u32,
        game: u16,
        manage: u16,
        slot: Option<String>,
        release: Option<String>,
        run: Option<String>,
    }

    let listeners: Vec<Listener> = serde_json::from_value(job(repo, "server-discover", &[])?)?;
    let mut services = Vec::new();
    for listener in listeners {
        let mut service = Service {
            pid: listener.pid,
            game: listener.game,
            manage: listener.manage,
            slot: listener.slot.unwrap_or_default(),
            release: listener.release.unwrap_or_default(),
            log: PathBuf::new(),
            work: None,
            portal_enabled: false,
            _import_parent: None,
        };
        if let Some(run) = listener.run {
            let dir = repo.join("run/native-gpui/reports").join(run);
            if os::plain(&dir.join("provisional-import")) {
                continue;
            }
            let work = repo
                .join("run/native-gpui/service/shared")
                .join(&service.slot);
            service.log = dir.join("service.log");
            let lease = work.join("launcher.lock");
            if os::plain(&work)
                && (!lease.try_exists()? || File::open(lease).is_ok())
                && service.receipt().is_ok()
            {
                service.work = Some(work);
                service.portal_enabled = os::plain(&dir.join("channel.opener"));
            }
        }
        services.push(service);
    }
    services.sort_by_key(|s| (!s.managed(), s.game));
    Ok(services)
}

pub fn start(repo: &Path, library: &Library, game: u16, manage: u16) -> Result<Service> {
    let slot = library.selected_slot.as_deref().context("请先选择存档")?;
    let release = library
        .selected_release
        .as_deref()
        .context("请先选择资源版本")?;
    start_instance(repo, library, slot, release, game, manage, None, false)
}

fn start_instance(
    repo: &Path,
    library: &Library,
    id: &str,
    release_id: &str,
    game: u16,
    manage: u16,
    replace: Option<&Service>,
    provisional_import: bool,
) -> Result<Service> {
    let slot = library
        .slots
        .iter()
        .find(|s| s.id == id)
        .context("存档不在当前列表中")?;
    let release = library
        .releases
        .iter()
        .find(|r| r.id == release_id)
        .context("资源版本不在当前资源库中")?;
    ensure!(
        release.superseded_by.is_none(),
        "当前资源发布已有同源原生类型修正版，不能继续启动旧版"
    );
    // Do not stop a functioning service until the explicitly chosen replacement
    // has passed the normal release verification.
    if replace.is_some() || release.native_schema_rebuilt {
        crate::library::verify_for_start(&library.root, release_id)?;
    }
    if provisional_import {
        ensure!(
            slot.template == "normal" && id.starts_with("slot-") && replace.is_none(),
            "官服新档只能使用独立的普通候选槽"
        );
    } else if let Some(package) = crate::library::trial_package(repo, id)? {
        ensure!(release.package == package, "恢复副本只能使用原内容包启动");
    }
    ensure!(
        game >= 1024 && manage >= 1024 && game != manage,
        "请使用两个不同的 1024–65535 端口"
    );
    let exe = backend::tool_binary(repo, "server")?;
    ensure!(exe.is_file(), "请先构建服务端 {}", path_text(&exe));
    let work = backend::subdirs(repo, &["run", "native-gpui", "service", "shared", id])?;
    ensure!(
        work == repo.join("run/native-gpui/service/shared").join(id),
        "存档目录被重定向"
    );
    let mut server = backend::command(&exe, &work);
    let quote = |path: &Path| serde_json::to_string(&path_text(path));
    let accounts = work.join("accounts");
    let account_db = accounts.join("players/shard-0/state.redb");
    let account_config = if provisional_import {
        ensure!(
            fs::read_dir(&work)?.next().is_none(),
            "导入候选目录已存在数据，未覆盖"
        );
        String::new()
    } else if slot.template == "maxed" && account_db.try_exists()? {
        ensure!(
            account_db.is_file() && os::plain(&account_db),
            "测试账号存档路径异常"
        );
        format!(
            "version_test_account_dir = {}\nversion_test_account_shared = true",
            quote(&accounts)?
        )
    } else {
        if id.starts_with("slot-") {
            server
                .arg("--launcher-template")
                .arg(if slot.template == "maxed" {
                    "maxed"
                } else {
                    "new-player"
                });
        } else {
            ensure!(
                work.join("state/logs/shard-0/state.redb").is_file(),
                "找不到原存档数据库"
            );
        }
        String::new()
    };
    let reports = backend::subdirs(repo, &["run", "native-gpui", "reports"])?;
    ensure!(
        reports == repo.join("run/native-gpui/reports"),
        "启动记录目录被重定向"
    );
    if let Some(service) = replace {
        service.stop()?;
    }
    for port in [game, manage] {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .with_context(|| format!("本机端口 {port} 不可用"))?;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let run = reports.join(format!("service-{stamp}-{}", std::process::id()));
    fs::create_dir(&run)?;
    if provisional_import {
        File::create_new(run.join("provisional-import"))?.sync_all()?;
        server.arg("--launcher-import-parent");
    }
    let config = run.join("server.toml");
    let log = run.join("service.log");
    let root = quote(&library.root)?;
    // The same local-only capability opens any confirmed WebPortal business.
    let portal_enabled = !provisional_import;
    if portal_enabled {
        let opener = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut file = tempfile::NamedTempFile::new_in(&run)?;
        file.write_all(opener.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(run.join("channel.opener"))
            .map_err(|error| error.error)?;
        server.env("DTNEXT_CHANNEL_OPENER", opener);
    }
    let channel_dir = repo.join("data/resource-cache/rhodes-channel");
    let channel_config = format!("communication_channel_dir = {}", quote(&channel_dir)?);
    // The import host is not a playable session. Do not reserve the usual
    // multiplayer ports of another running desktop instance.
    let import_listeners = if provisional_import {
        r#"arkhub_listen = "127.0.0.1:0"
autochess_listen = "127.0.0.1:0"
enemy_duel_listen = "127.0.0.1:0"
multiplay_listen = "127.0.0.1:0"
multiplay_v3_listen = "127.0.0.1:0""#
    } else {
        ""
    };
    fs::write(
        &config,
        format!(
            r#"listen = "127.0.0.1:{game}"
auth_mode = "single"
server_uid = "1"
shards = 1
log_dir = "state/logs"
config_path = "state/config.redb"
social_path = "state/social.redb"
{account_config}
{channel_config}
{import_listeners}
[storage]
require_shard_storage_on_start = true
[resource_update]
root = {root}
on_start = false
[asset_distribution]
platform = "windows"
region = "cn"
mode = "current"
[manage]
listen = "127.0.0.1:{manage}"
readonly = false
token_file = "state/admin-token"
"#
        ),
    )?;
    let output = File::create(&log)?;
    let mut child = server
        .arg("--config")
        .arg(config)
        .args(["--resource-release", release_id, "--launcher-slot", id])
        .stdin(if provisional_import {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(output.try_clone()?)
        .stderr(output)
        .spawn()
        .context("启动本机服务失败")?;
    let service = Service {
        pid: child.id(),
        game,
        manage,
        slot: id.to_owned(),
        release: release_id.to_owned(),
        log,
        work: Some(work),
        portal_enabled,
        _import_parent: child.stdin.take().map(std::sync::Arc::new),
    };
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            bail!(
                "服务启动失败（{status}），请查看 {}",
                path_text(&service.log)
            );
        }
        if os::listening(game, service.pid) && os::listening(manage, service.pid) {
            if let Err(error) = service.receipt() {
                if provisional_import {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                return Err(error);
            }
            return Ok(service);
        }
        if started.elapsed() >= Duration::from_secs(300) {
            // 只有两个端口均就绪的实例才能在重开窗口后被发现。
            service
                .stop()
                .context("启动超时，未能确认停服，请查看服务日志")?;
            bail!(
                "启动超时，服务已正常停止，请查看 {}",
                path_text(&service.log)
            );
        }
        sleep(Duration::from_millis(250));
    }
}

/// Allocate two isolated loopback ports. They are checked again by start_instance;
/// no existing running service or game is stopped or switched.
fn import_ports() -> Result<(u16, u16)> {
    let game = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let manage = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok((game.local_addr()?.port(), manage.local_addr()?.port()))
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

pub(crate) fn import_new_slot(
    repo: &Path,
    library: &Library,
    release: &crate::library::Release,
    name: &str,
    snapshot: &crate::native::official::Snapshot,
    preview: &Value,
) -> Result<()> {
    snapshot.check_release(release)?;
    snapshot.verify_receipt(preview, false, false)?;
    let slot = crate::library::draft_official_slot(repo, name, &snapshot.source)?;
    let parent = backend::subdirs(repo, &["run", "native-gpui", "service", "shared"])?;
    ensure!(
        parent == repo.join("run/native-gpui/service/shared"),
        "本地存档目录已重定向"
    );
    let dir = parent.join(&slot.id);
    fs::create_dir(&dir).context("新档目录已存在，未覆盖")?;
    let mut candidate_library = library.clone();
    candidate_library.slots.push(slot.clone());
    let result = (|| {
        let (game, manage) = import_ports()?;
        let service = start_instance(
            repo,
            &candidate_library,
            &slot.id,
            &release.id,
            game,
            manage,
            None,
            true,
        )?;
        let imported = (|| {
            let session = crate::native::Session::console(repo, &service, None)?;
            snapshot.create(&session, preview)
        })();
        // Close and durably save before making this slot visible; do not register
        // a partially imported player or retry a write with an unknown outcome.
        service
            .stop()
            .context("候选服务未确认正常停服，未登记新档")?;
        if let Some(run) = service.log.parent() {
            let reports = repo.join("run/native-gpui/reports");
            if run.parent() == Some(reports.as_path())
                && run.canonicalize().is_ok_and(|path| path == run)
                && os::plain(&run.join("provisional-import"))
            {
                let _ = fs::remove_dir_all(run);
            }
        }
        imported?;
        crate::library::register_official_slot(repo, slot.clone())?;
        Ok::<_, anyhow::Error>(())
    })();
    if let Err(err) = result {
        return match discard_import_slot(&dir, &parent, &slot.id) {
            Ok(()) => Err(err),
            Err(cleanup) => Err(err.context(format!(
                "未登记新档；独立候选 {} 未清理：{cleanup}",
                slot.id
            ))),
        };
    }
    Ok(())
}

impl Service {
    pub fn managed(&self) -> bool {
        self.work.is_some()
    }

    pub fn portal_enabled(&self) -> bool {
        self.managed() && self.portal_enabled
    }

    fn portal_call<T: serde::de::DeserializeOwned + 'static>(
        &self,
        path: &str,
        body: Option<&dtnext_contract::web_portal::Open>,
    ) -> Result<T> {
        ensure!(self.portal_enabled(), "当前实例未启用本地网页 SDK");
        self.managed_work()?;
        ensure!(
            os::listening(self.game, self.pid) && os::listening(self.manage, self.pid),
            "本地服务实例已变动"
        );
        let run = self.log.parent().context("没有本地托管记录")?;
        let marker = run.join("channel.opener");
        ensure!(os::plain(&marker), "网页启动凭据无效");
        let opener = String::from_utf8(backend::read_limit(&marker, 64)?)
            .map_err(|_| anyhow::anyhow!("网页启动凭据无效"))?;
        ensure!(backend::hex64(&opener), "网页启动凭据无效");
        let mut opener = reqwest::header::HeaderValue::from_bytes(opener.as_bytes())
            .map_err(|_| anyhow::anyhow!("网页启动凭据无效"))?;
        opener.set_sensitive(true);
        #[derive(Deserialize)]
        struct Envelope<T> {
            code: i64,
            data: T,
        }
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()?;
        let url = format!(
            "http://127.0.0.1:{}{}{path}",
            self.game,
            dtnext_contract::web_portal::SDK_ROOT
        );
        let builder = if let Some(body) = body {
            client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(serde_json::to_vec(body)?)
        } else {
            client.get(url)
        };
        let response = builder
            .header("X-DTNext-Web-Portal-Opener", opener)
            .send()
            .map_err(|_| anyhow::anyhow!("无法连接本地网页 SDK"))?;
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "本地网页 SDK 暂不可用（HTTP {}）",
            response.status()
        );
        let mut bytes = Vec::new();
        response
            .take(8193)
            .read_to_end(&mut bytes)
            .map_err(|_| anyhow::anyhow!("无法读取网页 SDK 响应"))?;
        ensure!(bytes.len() <= 8192, "网页 SDK 响应超长");
        let receipt: Envelope<T> = dtnext_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("本地网页 SDK 响应错误"))?;
        ensure!(receipt.code == 0, "本地网页 SDK 请求失败");
        ensure!(os::listening(self.game, self.pid), "本地服务实例已变动");
        self.receipt()?;
        Ok(receipt.data)
    }
    pub fn portal_states(&self) -> Result<Vec<dtnext_contract::web_portal::State>> {
        #[derive(Deserialize)]
        struct Data {
            portals: Vec<dtnext_contract::web_portal::State>,
        }
        Ok(self.portal_call::<Data>("/state", None)?.portals)
    }
    pub fn portal_page(&self, target: dtnext_contract::web_portal::Target) -> Result<String> {
        use dtnext_contract::web_portal::{Open, Opened};
        let response: Opened = self.portal_call(
            "/open",
            Some(&Open {
                target,
                pool_id: None,
            }),
        )?;
        let ticket = response.ticket;
        ensure!(
            response.target == target
                && response.page == target.page()
                && ticket.len() == 43
                && ticket
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "网页 SDK 票据无效"
        );
        Ok(format!(
            "http://127.0.0.1:{}{}#ticket={ticket}",
            self.game,
            target.page()
        ))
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

    pub fn restart(&self, repo: &Path, library: &Library, target: &str) -> Result<Service> {
        let current = library
            .effective_release(&self.release)
            .context("运行中的资源不在当前库中")?;
        ensure!(
            target == current.id
                || (Some(&self.slot) == library.selected_slot.as_ref()
                    && Some(target) == library.selected_release.as_deref()),
            "资源或存档选择已经变化，请刷新后重新确认"
        );
        start_instance(
            repo,
            library,
            &self.slot,
            target,
            self.game,
            self.manage,
            Some(self),
            false,
        )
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
