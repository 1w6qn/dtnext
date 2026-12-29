use super::{backend, os};
use crate::service::Listener;
use anyhow::Result;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Deserialize)]
struct ServiceListeners {
    listen: SocketAddrV4,
    manage: ManageListener,
}

#[derive(Deserialize)]
struct ManageListener {
    listen: SocketAddrV4,
}

fn desktop_port(address: SocketAddrV4) -> Option<u16> {
    (*address.ip() == Ipv4Addr::LOCALHOST && address.port() >= 1024).then_some(address.port())
}

// 发现外部服务只检查桌面启动配置与监听归属，不读取管理凭据。
pub(super) fn discover(repo: &Path) -> Result<Value> {
    let repo = repo.canonicalize()?;
    let reports = repo.join("run/native-gpui/reports");
    let pids: Vec<_> = os::processes("dtnext")
        .into_iter()
        .map(Pid::from_u32)
        .collect();
    if pids.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
    );
    let directory = Regex::new(r"^service-[0-9]+-[0-9]+$")?;
    let slot_pattern = Regex::new(r"^(normal|maxed|slot-[a-f0-9]{16})$")?;
    let found: Vec<_> = system
        .processes()
        .iter()
        .filter_map(|(id, process)| {
            let pid = id.as_u32();
            let handle = os::Process::server(&repo, pid)?;
            let args = process.cmd();
            let argument = |key: &str| {
                args.windows(2)
                    .find(|pair| pair[0] == key)
                    .map(|pair| &pair[1])
            };
            let slot = argument("--launcher-slot")
                .and_then(|arg| arg.to_str())
                .filter(|s| slot_pattern.is_match(s));
            let release = if slot.is_some() {
                Some(
                    argument("--resource-release")?
                        .to_str()
                        .filter(|id| backend::hex64(id))?,
                )
            } else {
                None
            };
            if slot.is_none() && !args.iter().any(|arg| arg == "--launcher-stdin") {
                return None;
            }
            let config = Path::new(argument("--config")?);
            let parent = config.parent()?;
            if config.file_name()? != "server.toml"
                || !directory.is_match(parent.file_name()?.to_str()?)
                || !config.is_absolute()
                || !os::plain(config)
                || parent.parent()?.canonicalize().ok()? != reports
            {
                return None;
            }
            let text = String::from_utf8(backend::read_limit(config, 16384).ok()?).ok()?;
            let listeners: ServiceListeners = toml::from_str(&text).ok()?;
            let game = desktop_port(listeners.listen)?;
            let manage = desktop_port(listeners.manage.listen)?;
            (game != manage
                && handle.running()
                && os::listening(game, pid)
                && os::listening(manage, pid))
            .then(|| Listener {
                pid,
                game,
                manage,
                slot: slot.map(str::to_owned),
                release: release.map(str::to_owned),
                run: slot.and_then(|_| parent.file_name()?.to_str().map(str::to_owned)),
            })
        })
        .collect();
    Ok(serde_json::to_value(found)?)
}
