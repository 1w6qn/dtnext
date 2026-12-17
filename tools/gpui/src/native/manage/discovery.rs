use super::{backend, os};
use anyhow::Result;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

fn port(pattern: &Regex, text: &str) -> Option<u16> {
    let port = pattern.captures(text)?[1].parse().ok()?;
    (port >= 1024).then_some(port)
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
        return Ok(json!([]));
    }
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
    );
    let directory = Regex::new(r"^service-[0-9]+-[0-9]+$")?;
    let game = Regex::new(r#"\Alisten\s*=\s*"127\.0\.0\.1:([0-9]{4,5})""#)?;
    let manage = Regex::new(r#"(?m)^\[manage\]\s*\r?\nlisten\s*=\s*"127\.0\.0\.1:([0-9]{4,5})""#)?;
    let found = system
        .processes()
        .iter()
        .filter_map(|(id, process)| {
            let pid = id.as_u32();
            let handle = os::Process::server(&repo, pid)?;
            let args = process.cmd();
            if !args.iter().any(|arg| arg == "--launcher-stdin") {
                return None;
            }
            let config = Path::new(&args.windows(2).find(|pair| pair[0] == "--config")?[1]);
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
            let game = port(&game, &text)?;
            let manage = port(&manage, &text)?;
            (game != manage
                && handle.running()
                && os::listening(game, pid)
                && os::listening(manage, pid))
            .then(|| json!({"pid":pid, "game":game, "manage":manage}))
        })
        .collect();
    Ok(Value::Array(found))
}
