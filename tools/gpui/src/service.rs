use crate::backend;
use crate::catalog::resources::Release;
use anyhow::{Context, Result, ensure};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    fs::{self, File},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub(crate) struct OldSave {
    pub(crate) kind: &'static str,
    pub(crate) release: String,
    pub(crate) folder: PathBuf,
}

pub(crate) fn old_saves(repo: &Path, maxed: bool) -> Result<Vec<OldSave>> {
    let mode = if maxed { "maxed" } else { "normal" };
    if repo
        .join("run/native-gpui/service/shared")
        .join(mode)
        .exists()
    {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for (kind, relative) in [
        ("gpui", "run/native-gpui/service"),
        ("legacy", "run/native-gui"),
    ] {
        let root = repo.join(relative);
        match root.canonicalize() {
            Ok(path) if path == root => {}
            Ok(_) => anyhow::bail!("旧存档根目录指向了其他位置"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let Some(release) = entry.file_name().into_string().ok() else {
                continue;
            };
            if release.len() != 64
                || !release
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                continue;
            }
            let folder = entry.path().join(mode);
            let payload = if maxed {
                folder.join("accounts").join(&release)
            } else {
                folder.join("state")
            };
            match payload.canonicalize() {
                Ok(path) if path == payload => {}
                Ok(_) => anyhow::bail!("旧存档目录指向了其他位置"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            }
            let mut populated = false;
            for item in fs::read_dir(&payload)? {
                if !item?.file_name().eq_ignore_ascii_case("admin-token") {
                    populated = true;
                    break;
                }
            }
            if populated {
                found.push(OldSave {
                    kind,
                    release,
                    folder,
                });
            }
        }
    }
    found.sort_by(|a, b| (a.kind, &a.release).cmp(&(b.kind, &b.release)));
    Ok(found)
}

pub(crate) enum ManageJob {
    Query,
    Save,
}

enum ManagedProcess {
    Own(Child),
    Reconnected { pid: u32, probe: crate::service_status::Probe },
}

pub struct LocalService {
    process: ManagedProcess,
    pub slot: String,
    run: PathBuf,
    _lease: File,
    initial_materialization: bool,
    pub work: PathBuf,
    pub log: PathBuf,
    pub manage_port: u16,
    pub game_port: u16,
    pub stopping: bool,
    pub writable: bool,
    pub client_version: String,
    pub resource_version: String,
    pub release_id: String,
}
impl LocalService {
    pub fn start(
        repo: &Path,
        release: &Release,
        game: u16,
        manage: u16,
        selected: &crate::save_profiles::Slot,
        regulation: Option<&Path>,
        writable: bool,
    ) -> Result<Self> {
        if let Some(trial) = &selected.trial {
            ensure!(release.package.file_name().and_then(|n| n.to_str()) == Some(&trial.package),
                "测试副本仅可在原内容包使用：{}", trial.package);
        }
        let profile = selected.id.as_str();
        ensure!(!profile.is_empty() && !selected.removed, "请先创建或选择存档");
        let legacy_maxed = selected.legacy_maxed_storage(repo)?;
        ensure!(
            game >= 1024 && manage >= 1024 && game != manage,
            "请输入互不相同的 1024–65535 端口。"
        );
        for port in [game, manage] {
            TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
                .with_context(|| format!("本机端口 {port} 被占用；没有停止任何外部服务"))?;
        }
        let mut command = backend::tool_command(repo, "server", &["tmp", "gpui-build"])?;
        let slot = selected.work_dir(repo);
        ensure!(!selected.legacy() || selected.snapshot_path(repo).is_file(),
            "旧档目录未找到；请在存档库新建编号存档");
        let work = backend::subdirs(repo, &["run", "native-gpui", "service", "shared", profile])?;
        ensure!(work == slot, "共用存档目录指向了其他位置，拒绝启动");
        let mut opts = fs::OpenOptions::new();
        opts.read(true).write(true).create(true);
        #[cfg(windows)]
        opts.share_mode(0);
        let lease = opts
            .open(work.join("launcher.lock"))
            .context("同一个 GPUI 存档目录已由其他窗口使用")?;
        selected.ensure_not_hosted(repo)?;
        // The shard may open an empty database before creating the player, so
        // capture absence under the slot lease before spawning the service.
        let initial_materialization = !selected.legacy() && selected.trial.is_none()
            && selected.last_played.is_none() && selected.imported_at("1").is_none()
            && matches!(selected.snapshot_path(repo).try_exists(), Ok(false));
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
        let account = if legacy_maxed {
            format!(
                "version_test_account_dir = {}\nversion_test_account_shared = true\n",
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
[storage]
require_shard_storage_on_start = true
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
        let output = File::create(&log)?;
        if !legacy_maxed && !selected.legacy() {
            command.arg("--launcher-template").arg(if selected.template.maxed() { "maxed" } else { "new-player" });
        }
        let process = command
            .current_dir(&work)
            .arg("--config")
            .arg(config)
            .arg("--resource-release")
            .arg(&release.id)
            .arg("--launcher-slot")
            .arg(profile)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output)
            .spawn()
            .context("启动本机 DTNext 服务")?;
        Ok(Self {
            process: ManagedProcess::Own(process),
            slot: profile.to_owned(),
            run,
            _lease: lease,
            initial_materialization,
            work,
            log,
            manage_port: manage,
            game_port: game,
            stopping: false,
            writable,
            client_version: release.client.clone(),
            resource_version: release.assets.clone(),
            release_id: release.id.clone(),
        })
    }
    pub(crate) fn manage_command(
        &self,
        repo: &Path,
        script: ManageJob,
        kind: &str,
    ) -> Result<Command> {
        let name = match script {
            ManageJob::Query => "manage-query",
            ManageJob::Save => "save-action",
        };
        let mut cmd = backend::desktop_job(repo, name)?;
        cmd.args(["-Kind", kind]);
        self.bind_manage_command(&mut cmd);
        Ok(cmd)
    }

    pub(crate) fn bind_manage_command(&self, cmd: &mut Command) {
        cmd.arg("-ServiceId")
            .arg(self.id().to_string())
            .arg("-ManagePort")
            .arg(self.manage_port.to_string())
            .arg("-ServiceWork")
            .arg(crate::path_text(&self.work));
    }

    pub(crate) fn initial_materialization_pending(&self) -> bool {
        self.initial_materialization && matches!(self.run.join("host.json").try_exists(), Ok(false))
    }

    pub(crate) fn status_probe(&self) -> crate::service_status::Probe {
        #[cfg(windows)]
        use std::os::windows::io::AsHandle;
        let process = match &self.process {
            ManagedProcess::Own(process) => process,
            ManagedProcess::Reconnected { probe, .. } => return probe.duplicate(),
        };
        crate::service_status::Probe {
            game: self.game_port, manage: self.manage_port,
            expected_pc: self.client_version.clone(), expected_resource: self.resource_version.clone(),
            #[cfg(windows)]
            process: process.as_handle().try_clone_to_owned().ok(),
        }
    }

    pub fn id(&self) -> u32 {
        match &self.process {
            ManagedProcess::Own(child) => child.id(),
            ManagedProcess::Reconnected { pid, .. } => *pid,
        }
    }

    // A dead PID, trigger file, or closed window alone is not a successful receipt.
    pub fn status(&mut self) -> Result<Option<bool>> {
        let clean = match &mut self.process {
            ManagedProcess::Own(child) => match child.try_wait()? {
                Some(exit) => exit.success(),
                None => return Ok(None),
            },
            ManagedProcess::Reconnected { probe, .. } if probe.alive() => return Ok(None),
            ManagedProcess::Reconnected { .. } => true,
        };
        Ok(Some(clean && self.identity("stopped.json").is_ok()))
    }

    fn identity(&self, file: &str) -> Result<Vec<u8>> {
        let path = self.run.join(file);
        ensure!(path.canonicalize()? == path && path.is_file(), "托管凭据位置已改变");
        let bytes = backend::read_limit(&path, 2048)?;
        let marker: serde_json::Value = dtnext_json::from_slice(&bytes)?;
        ensure!(marker["schema"] == 1 && marker["pid"] == self.id() && marker["slot"] == self.slot
            && marker["release"] == self.release_id
            && marker["run"].as_str() == self.run.file_name().and_then(|s| s.to_str()),
            "实例、档位或版本已变化，请重新确认");
        Ok(bytes)
    }

    pub fn reconnect(
        repo: &Path, release: &Release, selected: &crate::save_profiles::Slot,
        external: &crate::service_status::External, sample: &crate::service_status::Sample,
    ) -> Result<Self> {
        use crate::service_status::State;
        ensure!(!selected.id.is_empty() && !selected.removed
            && external.slot.as_deref() == Some(selected.id.as_str())
            && external.release.as_deref() == Some(release.id.as_str()),
            "请先选回此实例使用的档位和资源版本");
        ensure!(sample.checked.elapsed().as_secs() < 12 && sample.state == State::Ready
            && sample.pc.as_deref() == Some(&release.client) && sample.resource.as_deref() == Some(&release.assets),
            "服务状态或版本尚未核对，请重新查找");
        let folder = external.run.as_deref().context("旧版服务只能在原启动窗口管理")?;
        ensure!(folder.strip_prefix("service-").and_then(|s| s.split_once('-')).is_some_and(
            |(ns, pid)| ns.parse::<u128>().is_ok() && pid.parse::<u32>().is_ok()), "无法定位启动记录");
        let run = repo.join("run/native-gpui/reports").join(folder);
        let work = selected.work_dir(repo);
        ensure!(run.canonicalize()? == run && work.canonicalize()? == work, "实例目录指向其他位置");
        let lease_path = work.join("launcher.lock");
        ensure!(lease_path.canonicalize()? == lease_path, "启动锁已失效");
        let mut opts = fs::OpenOptions::new();
        opts.read(true).write(true);
        #[cfg(windows)]
        opts.share_mode(0);
        let lease = opts.open(lease_path).context("该实例仍由别的窗口管理，仅允许查看")?;
        let mut probe = external.probe().filter(|p| p.alive()).context("该进程已退出")?;
        probe.expected_pc.clone_from(&release.client);
        probe.expected_resource.clone_from(&release.assets);
        let service = Self {
            process: ManagedProcess::Reconnected { pid: external.pid, probe },
            slot: selected.id.clone(),
            log: run.join("service.log"), run, _lease: lease, work,
            initial_materialization: false,
            manage_port: external.manage, game_port: external.game, stopping: false, writable: false,
            release_id: release.id.clone(), client_version: release.client.clone(),
            resource_version: release.assets.clone(),
        };
        service.identity("host.json")?;
        ensure!(!service.run.join("stop.request").try_exists()?
            && !service.run.join("stopped.json").try_exists()?, "已有停服请求，请等待回执");
        Ok(service)
    }

    pub fn stop(&mut self) -> Result<()> {
        use std::io::Write;
        ensure!(!self.stopping && self.status()?.is_none(), "实例正在停止或已经退出");
        let receipt = self.identity("host.json")?;
        let path = self.run.join("stop.request");
        let pending = self.run.join(format!("stop-{}.tmp", std::process::id()));
        let mut file = File::create_new(&pending)?;
        file.write_all(&receipt)?;
        file.sync_all()?;
        drop(file);
        ensure!(!path.try_exists()?, "已有停服请求，未重复发送");
        fs::rename(pending, path)?;
        self.stopping = true;
        Ok(())
    }
}
