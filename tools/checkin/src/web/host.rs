use crate::config;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) const LOCK: &str = "service.lock";
const HOST: &str = "host.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Host {
    data_dir: PathBuf,
    version: String,
    pub port: u16,
    pub pid: u32,
    id: Option<String>,
    setup_required: bool,
}

impl Host {
    pub(super) fn new(dir: &Path, port: u16) -> Self {
        Self {
            data_dir: dir.to_owned(),
            version: env!("CARGO_PKG_VERSION").into(),
            port,
            pid: process::id(),
            id: Some(super::store::random_id()),
            setup_required: !dir.join(super::store::VAULT).is_file(),
        }
    }
    pub(super) fn publish(&self) -> Result<()> {
        config::save(&self.data_dir.join(HOST), self)
    }
    pub(super) fn stop_path(&self) -> PathBuf {
        self.data_dir
            .join(format!("stop-{}", self.id.as_deref().unwrap_or_default()))
    }
    pub(super) fn retire(&self) {
        let _ = fs::remove_file(self.data_dir.join(HOST));
        let _ = fs::remove_file(self.stop_path());
    }
}

pub(crate) fn status(dir: &Path) -> Result<Host> {
    let lock = dir.join(LOCK);
    if lock.is_file() {
        match config::lock(&lock, false) {
            Ok(_) => {}
            Err(err) => {
                let io = err
                    .downcast_ref::<std::io::Error>()
                    .context("无法核对服务状态")?;
                if io.kind() != ErrorKind::WouldBlock
                    && io.raw_os_error() != fs2::lock_contended_error().raw_os_error()
                {
                    return Err(err);
                }
                let mut host: Host = serde_json::from_value(
                    config::load(&dir.join(HOST)).context("服务正在启动或停止")?,
                )?;
                ensure!(
                    host.id
                        .as_deref()
                        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())),
                    "服务实例 ID 无效"
                );
                host.data_dir = dir.into();
                host.setup_required = !dir.join(super::store::VAULT).is_file();
                return Ok(host);
            }
        }
    }
    let mut host = Host::new(
        dir,
        env::var("WEBUI_PORT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(8787),
    );
    host.id = None;
    host.pid = 0;
    Ok(host)
}

pub(crate) fn start(dir: &Path, port: u16) -> Result<Host> {
    fs::create_dir_all(dir)?;
    let _guard = config::lock(&dir.join("control.lock"), true)?;
    let active = status(dir)?;
    if active.pid != 0 {
        return Ok(active);
    }
    let error_path = dir.join("service.log");
    let mut cmd = Command::new(env::current_exe()?);
    cmd.arg("web")
        .arg("--port")
        .arg(port.to_string())
        .arg("--data-dir")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&error_path)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().context("无法启动账号自动化控制台")?;
    let since = Instant::now();
    loop {
        if let Some(exit) = child.try_wait()? {
            let message = fs::read_to_string(error_path).unwrap_or_default();
            bail!("启动失败（{exit}）{}", message.trim());
        }
        if let Ok(host) = status(dir) {
            if host.pid == child.id() && host.port == port {
                return Ok(host);
            }
        }
        if since.elapsed() > Duration::from_secs(15) {
            if let Ok(host) = status(dir) {
                if host.pid == child.id() {
                    return Ok(host);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            bail!("控制台启动超时");
        }
        thread::sleep(Duration::from_millis(80));
    }
}

pub(crate) fn stop(dir: &Path, instance: Option<&str>) -> Result<Host> {
    let old = status(dir)?;
    if old.pid == 0 {
        return Ok(old);
    }
    let _guard = config::lock(&dir.join("control.lock"), true)?;
    let host = status(dir)?;
    ensure!(
        host.id == old.id && instance.is_none_or(|s| host.id.as_deref() == Some(s)),
        "服务实例已更换，请刷新状态"
    );
    File::create(host.stop_path())?;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(55) {
        if let Ok(new) = status(dir) {
            if new.pid == 0 || new.id != host.id {
                return Ok(new);
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!("控制台仍在等待当前请求结束，已发出停止信号")
}
