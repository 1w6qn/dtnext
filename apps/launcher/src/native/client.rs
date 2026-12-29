use super::{Args, Job, installed_resource, os};
use crate::{backend, path_text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

mod bridge;
mod import;
mod live;
mod plugins;
mod tool;
mod windows;

use crate::backend::safe_path as local_drive;
pub(crate) use bridge::Status as BridgeStatus;
pub(super) use bridge::{bridge_status, bridge_status_at, install_path};
use tool::{Purpose, Tool};

pub(super) fn sync_player_save(repo: &Path, pid: u32, port: u16, uid: &str) -> Result<bool> {
    let processes = os::processes("Arknights");
    let [game_pid] = processes.as_slice() else {
        ensure!(processes.is_empty(), "多个游戏进程，无法确定同步目标");
        return Ok(false);
    };
    let exe = os::process_path(*game_pid).context("无法确认游戏路径")?;
    let dir = exe
        .parent()
        .and_then(|path| directory(&path_text(path)))
        .context("无法确认客户端安装目录")?;
    let cli = tool::resolve(repo, &dir, Purpose::Runtime)?;
    ensure!(os::listening(port, pid), "游戏服务已停止");
    let result = live::automation(&cli, "sync_player_save", json!({"uid":uid,"port":port}))?;
    result["requested"].as_bool().context("未收到同步回执")
}

pub(super) fn job(name: &str) -> Option<Job> {
    Some(match name {
        "client-inspect" => |args| Ok(inspect(args)),
        "client-live" => live::sample,
        "client-plugins" => plugins::settings,
        "client-bridge" => bridge::apply,
        "official-import" => import::run,
        "bridge-resolve" => resolve_tool,
        _ => return None,
    })
}

fn resolve_tool(args: &Args) -> Result<Value> {
    let purpose = match args.get("Purpose").unwrap_or("solver") {
        "solver" => Purpose::Solver,
        "runtime" => Purpose::Runtime,
        _ => bail!("桥工具用途无效。"),
    };
    let dir = directory(args.req("GameDir")?).context("请先选择可验证的游戏目录。")?;
    let path = tool::resolve(args.repo(), &dir, purpose)?;
    Ok(json!({"path":path_text(&path)}))
}

pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    fn key(path: &Path) -> String {
        path_text(path)
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    }
    key(a) == key(b)
}

fn directory(input: &str) -> Option<PathBuf> {
    let path = Path::new(input.trim().trim_matches('"'));
    if !local_drive(path) {
        return None;
    }
    let dir = std::path::absolute(path).ok()?;
    for name in [
        "Arknights.exe",
        "Arknights_Data/globalgamemanagers",
        "UnityPlayer.dll",
        "GameAssembly.dll",
    ] {
        let path = dir.join(name);
        if !path.is_file() || !os::plain(&path) {
            return None;
        }
    }
    windows::signed_by(
        &dir.join("Arknights.exe"),
        "Shanghai Hypergryph Network Technology",
    )
    .then_some(dir)
}

fn running() -> Vec<PathBuf> {
    os::processes("Arknights")
        .into_iter()
        .filter_map(os::process_path)
        .filter_map(|path| path.parent().map(Path::to_owned))
        .collect()
}

fn candidates(args: &Args, record: Option<&Value>) -> (Vec<PathBuf>, &'static str) {
    if let Some(input) = args.get("GameDir").filter(|s| !s.is_empty()) {
        return (directory(input).into_iter().collect(), "手动选择");
    }
    let record = match record {
        Some(record) => record,
        None => &bridge::record(&install_path(args)),
    };
    let groups = [
        (
            "现有客户端安装记录",
            record["gameDir"]
                .as_str()
                .map(PathBuf::from)
                .into_iter()
                .collect::<Vec<_>>(),
        ),
        ("运行中的游戏", running()),
        ("鹰角启动器安装记录", windows::registered()),
        ("常见安装目录", windows::common()),
    ];
    let mut seen = BTreeSet::new();
    let mut found = BTreeMap::new();
    for (source, hints) in groups {
        for hint in hints
            .into_iter()
            .filter(|x| seen.insert(x.clone()))
            .take(300)
        {
            let base = path_text(&hint);
            let base = Path::new(base.trim().trim_matches('"'));
            for suffix in ["", "games/Arknights", "Arknights"] {
                let path = if suffix.is_empty() {
                    base.to_owned()
                } else {
                    base.join(suffix)
                };
                let key = path_text(&path).to_lowercase();
                if !found.contains_key(&key)
                    && let Some(dir) = directory(&path_text(&path))
                {
                    found
                        .entry(path_text(&dir).to_lowercase())
                        .or_insert((dir, source));
                }
            }
        }
    }
    let source = found.values().next().map(|row| row.1).unwrap_or_default();
    (found.into_values().map(|row| row.0).collect(), source)
}

pub(super) fn game(args: &Args) -> Result<PathBuf> {
    let (mut paths, _) = candidates(args, None);
    ensure!(
        paths.len() == 1,
        "未唯一识别到签名通过的本机国服游戏，请选择目录。"
    );
    Ok(paths.remove(0))
}

pub(super) fn version(game: &Path) -> Result<String> {
    let raw = backend::read_limit(&game.join("Arknights_Data/globalgamemanagers"), 16 << 20)
        .context("无法识别游戏版本。")?;
    let pattern = regex::bytes::Regex::new(
        r"(?-u)\x01\x00\x01\x01\x01\x00\x00\x00([\x05-\x10])\x00\x00\x00([0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5})\x00*\x01\x00\x00\x00",
    )?;
    let versions: BTreeSet<_> = pattern
        .captures_iter(&raw)
        .filter(|c| c[1][0] as usize == c[2].len())
        .map(|c| String::from_utf8_lossy(&c[2]).into_owned())
        .collect();
    ensure!(
        versions.len() == 1,
        "无法识别唯一的游戏版本，已取消私服启动。"
    );
    Ok(versions.into_iter().next().unwrap())
}

fn matches_game(pid: u32, dir: &Path) -> bool {
    os::process_path(pid).is_some_and(|p| same_path(&p, &dir.join("Arknights.exe")))
}

impl BridgeStatus {
    pub(crate) fn compatibility(self, current: Option<&str>, recorded: Option<&str>) -> String {
        use crate::window::tr;
        match (self, current, recorded) {
            (Self::Unverified, _, _) => {
                tr("组件或记录不匹配，暂停使用。先修复原客户端，再重新核验。").into()
            }
            (Self::Clean, _, _) => tr("当前为原版，已核对客户端签名和桥文件状态。").into(),
            (_, None, _) => tr("尚未读到游戏版本，不能判断适用性。").into(),
            (_, Some(current), Some(recorded)) if current != recorded => tr_format!(
                "版本不匹配：记录为 PC {recorded}，当前为 PC {current}。请勿沿用旧版。",
                "Version mismatch. Recorded PC version: {recorded}. Current PC version: {current}. Do not use the old bridge."
            ),
            (_, Some(current), Some(_)) => tr_format!(
                "已装文件与 PC {current} 的安装记录匹配；仍须核对本次启动结果。",
                "Installed files match the PC {current} installation record. Verify the result of this launch."
            ),
            (_, Some(_), None) => tr("已安装的桥文件与安装记录一致。").into(),
        }
    }
}

fn inspect(args: &Args) -> Value {
    let doc = bridge::record(&install_path(args));
    let (paths, source) = candidates(args, Some(&doc));
    let [dir] = paths.as_slice() else {
        if source == "手动选择" {
            return json!({"found":false,"message":"请选择本机完整国服安装目录。游戏主程序须通过鹰角签名检查。"});
        }
        let message = if paths.is_empty() {
            "未找到国服 PC 客户端，请选择游戏目录。"
        } else {
            "找到多个安装，请选择要使用的游戏。"
        };
        let candidates: Vec<_> = paths
            .iter()
            .map(|path| json!({"path":path_text(path),"version":version(path).ok()}))
            .collect();
        return json!({"found":false,"candidates":candidates,"message":message});
    };
    let pc = version(dir);
    let res = installed_resource(args.repo(), dir);
    let missing = res
        .as_ref()
        .err()
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let status = bridge::status(dir, &doc);
    let bridge_artifact = bridge::artifact(args.repo(), status, &doc);
    let recorded = doc["clientVersion"].as_str().filter(|version| {
        status == BridgeStatus::Registered
            && regex::Regex::new(r"^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5}$")
                .unwrap()
                .is_match(version)
    });
    let current = pc.as_deref().ok();
    let mismatch = current.zip(recorded).is_some_and(|(a, b)| a != b);
    let plugins = plugins::summary(dir);
    let plugin_tool = Tool::plugins(args.repo());
    let processes: Vec<_> = os::processes("Arknights")
        .into_iter()
        .filter(|&pid| matches_game(pid, dir))
        .collect();
    let pid = if let [pid] = processes.as_slice() {
        Some(*pid)
    } else {
        None
    };
    json!({
        "found":true, "path":path_text(dir), "source":source,
        "version":pc.as_ref().ok(), "versionMessage":pc.as_ref().err().map(ToString::to_string),
        "resourceVersion":res.as_ref().ok(), "resourceVersionMessage":res.as_ref().err().map(ToString::to_string),
        "resourceToolsMissing":missing, "sampledAtMs":chrono::Utc::now().timestamp_millis(),
        "bridgeStatus":status,
        "pluginToolIssue":plugin_tool.as_ref().err().map(crate::window::error_text),
        "canBuildBridge":args.repo().join("tools/il2cpp/bridge/Cargo.toml").is_file(),
        "bridgeArtifact":bridge_artifact, "bridgeRecordedVersion":recorded, "bridgeVersionMismatch":mismatch,
        "bridgeCompatibility":status.compatibility(current, recorded),
        "running":!processes.is_empty(),"pid":pid, "configuredPlugins":plugins.as_ref().ok(),
        "pluginMessage":plugins.as_ref().err().map(ToString::to_string)
    })
}

fn create_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("目标目录无效")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn official_observation_pid(repo: &Path, pid: u32) -> Result<PathBuf> {
    use super::official::observation::Block;
    let file = repo.join("run/native-gpui/client-switch/switch.state.json");
    if !os::plain(&file) {
        return Err(Block::LaunchOfficial.into());
    }
    let doc = bridge::record(&file);
    if doc["mode"] != "Official"
        || doc["status"] != "game-started-awaiting-client-verification"
        || doc["gamePid"].as_u64() != Some(pid as u64)
    {
        return Err(Block::LaunchOfficial.into());
    }
    let exe = PathBuf::from(doc["gameExe"].as_str().ok_or(Block::VerifyClient)?);
    let game = exe.parent().ok_or(Block::VerifyClient)?.to_owned();
    if !os::plain(&exe) || os::processes("Arknights") != vec![pid] || !matches_game(pid, &game) {
        return Err(Block::VerifyClient.into());
    }
    Ok(game)
}

pub(super) fn official_observation_target(repo: &Path) -> Result<(PathBuf, u32)> {
    use super::official::observation::Block;
    // Static installation evidence is checked first. An old receipt cannot be
    // mistaken for an active producer, even if a game process is running.
    let receipt = bridge::record(&dtnext_client_bridge::default_state_path(repo));
    if receipt["clientVersion"].as_str().is_none()
        || receipt["safeObservationCapability"].as_u64()
            != Some(dtnext_ops::official_observation::CAPABILITY as u64)
    {
        return Err(Block::UpdateBridge.into());
    }
    let pids = os::processes("Arknights");
    let [pid] = pids.as_slice() else {
        return Err(Block::LaunchOfficial.into());
    };
    let game = official_observation_pid(repo, *pid)?;
    let version = version(&game).map_err(|_| Block::VerifyClient)?;
    if receipt["clientVersion"].as_str() != Some(version.as_str()) {
        return Err(Block::UpdateBridge.into());
    }
    let cli = tool::resolve(repo, &game, Purpose::OfficialObservation)
        .map_err(|_| Block::UpdateBridge)?;
    Ok((cli, *pid))
}

pub(super) fn official_observation_output(cli: &Path, args: &[&str]) -> Result<Vec<u8>> {
    use super::official::observation::{Block, bridge_failure};
    use std::{
        io::Read,
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };
    fn bounded(
        mut input: impl Read + Send + 'static,
        limit: u64,
    ) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            (&mut input).take(limit + 1).read_to_end(&mut bytes)?;
            std::io::copy(&mut input, &mut std::io::sink())?;
            Ok(bytes)
        })
    }
    let mut child = backend::command(cli, cli.parent().ok_or(Block::BridgeUnavailable)?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Block::BridgeUnavailable)?;
    let reader = bounded(
        child.stdout.take().ok_or(Block::BridgeUnavailable)?,
        16 << 20,
    );
    // Only the fixed error category leaves this function. Never log stderr
    // or insert it into an observation/export.
    let diagnostic = bounded(child.stderr.take().ok_or(Block::BridgeUnavailable)?, 4096);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|_| Block::BridgeUnavailable)? {
            break Some(status);
        }
        // The local CLI has its own 3s transport deadline; let it report the
        // actual error before timing out the child.
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(25));
    };
    let bytes = reader
        .join()
        .map_err(|_| Block::BridgeUnavailable)?
        .map_err(|_| Block::BridgeUnavailable)?;
    let errors = diagnostic
        .join()
        .map_err(|_| Block::BridgeUnavailable)?
        .map_err(|_| Block::BridgeUnavailable)?;
    let status = status.ok_or(Block::ConnectionTimedOut)?;
    if !status.success() {
        return Err(if errors.len() <= 4096 {
            bridge_failure(&errors)
        } else {
            Block::BridgeUnavailable
        }
        .into());
    }
    if bytes.len() > 16 << 20 {
        return Err(Block::BridgeUnavailable.into());
    }
    Ok(bytes)
}
