use super::{Args, installed_resource, os};
use crate::{backend, path_text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

include!("client/desktop.rs");
mod import;
mod live {
    use super::{Args, bridge, fs, game, matches_game, os, resolve, version};
    use anyhow::{Context, Result, ensure};
    use chrono::{DateTime, Local};
    use regex::Regex;
    use serde_json::{Value, json};
    use std::{
        io::{Read, Seek, SeekFrom},
        path::{Path, PathBuf},
        sync::LazyLock,
        time::{Duration, Instant},
    };

    fn clean(text: &str) -> String {
        static SECRET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
        r#"(?i)\b(?:authorization|bearer|set-cookie|cookie|token|secret|password|passwd|captcha|smscode|sessionid|accesskey|credential|sdk[_-]?cred|sign(?:ature)?|phone(?:number)?|email|deviceid|open[_-]?id)\b|\b[a-z_-]*(?:token|secret|password|signature)\s*["']?\s*[:=]"#
    ).unwrap()
        });
        static ANSI: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").unwrap());
        static QUERY: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"(?i)\b(https?://[^\s'"?#]+)[?#][^\s'"]*"#).unwrap());
        static CONTROLS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}]").unwrap());
        let text = ANSI.replace_all(text, "");
        if SECRET.is_match(&text) {
            return "[含敏感字段，已隐藏]".into();
        }
        let text = QUERY.replace_all(&text, "$1?[隐藏]");
        let text = CONTROLS.replace_all(&text, " ");
        let mut chars = text.chars();
        let mut result: String = chars.by_ref().take(640).collect();
        if chars.next().is_some() {
            result.push('…');
        }
        result
    }

    fn field(value: &Value) -> String {
        match value {
            Value::String(s) => clean(s),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        }
    }

    fn tail(path: &Path) -> Result<Vec<String>> {
        let mut input = fs::File::open(path)?;
        let offset = input.metadata()?.len().saturating_sub(65536);
        input.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        input.take(65536).read_to_end(&mut bytes)?;
        let content = String::from_utf8_lossy(&bytes);
        let lines: Vec<_> = content.split('\n').skip(usize::from(offset > 0)).collect();
        Ok(lines[lines.len().saturating_sub(100)..]
            .iter()
            .map(|s| s.trim_end_matches('\r'))
            .filter(|s| !s.trim().is_empty())
            .map(clean)
            .collect())
    }

    fn log(id: &str, label: &str, paths: impl IntoIterator<Item = PathBuf>) -> Value {
        let mut row = json!({"id":id,"label":label,"available":false,"info":"没有生成该日志","updated":null,"lines":[]});
        let newest = paths
            .into_iter()
            .filter(|p| p.is_file() && os::plain(p))
            .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
            .max();
        if let Some((stamp, path)) = newest {
            if let Ok(lines) = tail(&path) {
                let stamp: DateTime<Local> = stamp.into();
                row["available"] = true.into();
                row["updated"] = stamp.format("%Y-%m-%d %H:%M:%S").to_string().into();
                row["lines"] = json!(lines);
                row["info"] = "最近 100 行以内，已脱敏".into();
            } else {
                row["info"] = "文件暂不可读取，刷新重试".into();
            }
        }
        row
    }

    fn files(repo: &Path, dir: Option<&Path>, pid: Option<u32>) -> Vec<Value> {
        let unity = |name: &str| {
            std::env::var_os("USERPROFILE").map(|home| {
                PathBuf::from(home)
                    .join("AppData/LocalLow/Hypergryph/Arknights")
                    .join(name)
            })
        };
        let mut temps = vec![repo.join("tmp/temp"), repo.join("tmp/gpui-build")];
        temps.extend(std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Temp")));
        let mut logs = Vec::new();
        if let Some(dir) = dir {
            let folder = dir.join("dtnext-recordings/logs");
            if let Some(pid) = pid {
                logs.push(folder.join(format!("bridge-{pid}.log")));
            } else if os::plain(&folder)
                && let Ok(iter) = fs::read_dir(folder)
            {
                logs.extend(iter.flatten().filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    (name.starts_with("bridge-") && name.ends_with(".log")).then(|| entry.path())
                }));
            }
        }
        vec![
            log("unity", "Unity 当前日志", unity("Player.log")),
            log("previous", "Unity 上次运行", unity("Player-prev.log")),
            log(
                "loader",
                "桥加载器",
                temps.iter().map(|p| p.join("dtnext-il2cpp-loader.log")),
            ),
            log("bridge", "客户端桥", logs),
            log(
                "download",
                "SDK 下载日志",
                unity("sdklogs/HGDownloadLog.log"),
            ),
        ]
    }

    fn query(cli: &Path, request: Value) -> Result<Value> {
        let data = bridge::output(cli, &["--quiet", "raw", &request.to_string()], false)?;
        Ok(dtnext_json::from_slice(&data)?)
    }

    pub(super) fn automation(cli: &Path, command: &str, params: Value) -> Result<Value> {
        let token = format!("gpui-{}", uuid::Uuid::new_v4().simple());
        let start = Instant::now();
        let mut reply = query(
            cli,
            json!({"op":"automation","name":"submit","args":[{
                "command":command,"params":params,"timeoutMs":2000,"clientToken":token
            }]}),
        )?;
        while matches!(reply["state"].as_str(), Some("pending" | "running")) {
            ensure!(start.elapsed() < Duration::from_secs(4), "等待状态超时");
            std::thread::sleep(Duration::from_millis(100));
            reply = query(
                cli,
                json!({"op":"automation","name":"status","args":[{"clientToken":token}]}),
            )?;
        }
        ensure!(reply["state"] == "completed", "实时状态不可用");
        Ok(reply["result"].take())
    }

    fn state(cli: &Path) -> Result<Value> {
        let state = automation(cli, "game_state", json!({}))?;
        let local = &state["localService"];
        let connection = local.is_object().then(|| {
        let endpoint = local["endpoint"].as_str().filter(|s|
            s.strip_prefix("http://127.0.0.1:").is_some_and(|p|(1..=5).contains(&p.len()) && p.bytes().all(|c|c.is_ascii_digit())));
        json!({"enabled":local["enabled"].as_bool(),"remote":local["remote"].as_bool(),"ready":local["ready"].as_bool(),
            "synced":local["synced"].as_bool(),"phase":field(&local["phase"]),"error":field(&local["error"]),"endpoint":endpoint})
    });
        let b = &state["battle"];
        let battle = (b["inBattle"] == true).then(|| {
            json!({"frame":b["frame"].as_u64(),"seconds":b["time"].as_f64(),
        "paused":b["paused"].as_bool(),"finished":b["finished"].as_bool()})
        });
        Ok(
            json!({"state":"ready","reason":null,"scene":field(&state["scene"]["name"]), "interactive":state["scene"]["isLoaded"] == true && state["overlay"]["hud"]["inputReady"] == true,"connection":connection,"battle":battle}),
        )
    }

    fn network_line(entry: &Value) -> Option<String> {
        if entry["kind"] != "http" {
            return None;
        }
        let url = reqwest::Url::parse(entry["url"].as_str()?).ok()?;
        let host = url.host_str()?;
        if !url.username().is_empty()
            || url.password().is_some()
            || !(host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|addr| addr.is_loopback()))
        {
            return None;
        }
        let path = url.path();
        if !path.starts_with('/')
            || path.len() > 201
            || !path
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_./-".contains(&c))
        {
            return None;
        }
        Some(format!(
            "{} {} · {} {}",
            field(&entry["method"]),
            clean(path),
            field(&entry["status"]),
            field(&entry["state"])
        ))
    }

    fn events(cli: Option<&Path>, network: bool) -> Value {
        let (id, label, request, key, available, empty, failed) = if network {
            (
                "network",
                "本机网络摘要",
                json!({"op":"network","name":"list","args":[{"limit":80}]}),
                "entries",
                "仅本机 HTTP 方法、路径与响应状态，不显示请求正文",
                "无本机 HTTP 记录，可能未启用网络监视插件",
                "网络监视查询不可用",
            )
        } else {
            (
                "events",
                "Unity 实时事件",
                json!({"op":"events","name":"unity-log","limit":80}),
                "events",
                "实时事件环最近记录",
                "尚无事件，可能未启用 Unity 日志插件",
                "事件环不可用",
            )
        };
        let mut lines = Vec::new();
        let info = if let Some(cli) = cli {
            if let Ok(reply) = query(cli, request) {
                for e in reply[key].as_array().into_iter().flatten().take(80) {
                    if network {
                        lines.extend(network_line(e));
                    } else if e["text"].as_str().is_some_and(|s| !s.is_empty()) {
                        lines.push(format!("[{}] {}", field(&e["kind"]), field(&e["text"])));
                    }
                }
                if lines.is_empty() { empty } else { available }
            } else {
                failed
            }
        } else {
            "桥不可用"
        };
        json!({"id":id,"label":label,"available":cli.is_some(),"info":info,"updated":null,"lines":lines})
    }

    pub(super) fn sample(args: &Args) -> Result<Value> {
        let game = game(args).ok();
        let dir = game.as_deref();
        let all = os::processes("Arknights");
        let mut matches = all
            .iter()
            .copied()
            .filter(|&pid| dir.is_some_and(|dir| matches_game(pid, dir)));
        let pid = matches.next().filter(|_| matches.next().is_none());
        let mut cli = None;
        let unavailable = |reason: &str| json!({"state":"unavailable","reason":reason,"scene":null,"connection":null,"battle":null});
        let runtime = match all.len() {
            0 => unavailable("游戏未运行"),
            1 if pid.is_none() => unavailable("运行中的客户端与已校验的安装目录不一致"),
            1 => match resolve(args.repo(), dir.context("游戏目录不可用")?, "runtime") {
                Err(e) => unavailable(&e.to_string()),
                Ok((tool, _)) => match state(&tool) {
                    Ok(value) => {
                        cli = Some(tool);
                        value
                    }
                    Err(_) => unavailable("实时状态接口未返回，仍可查看文件日志"),
                },
            },
            _ => unavailable("检测到多个客户端，为避免读取错误进程，未查询桥"),
        };
        let logs = if args.flag("ConnectionOnly") {
            Vec::new()
        } else {
            let mut logs = files(args.repo(), dir, pid);
            logs.push(events(cli.as_deref(), false));
            logs.push(events(cli.as_deref(), true));
            logs
        };
        Ok(
            json!({"schema":1,"sampledAt":Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "running":pid.is_some(),"pid":pid,"version":dir.and_then(|dir|version(dir).ok()),"runtime":runtime,"logs":logs}),
        )
    }
}
mod plugins;

pub(super) use bridge::{bridge_status, bridge_status_at, resolve};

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
    let (cli, _) = resolve(repo, &dir, "runtime")?;
    ensure!(os::listening(port, pid), "游戏服务已停止");
    let result = live::automation(&cli, "sync_player_save", json!({"uid":uid,"port":port}))?;
    result["requested"].as_bool().context("未收到同步回执")
}

pub(super) fn run(op: &str, args: &Args) -> Result<Value> {
    match op {
        "client-inspect" => Ok(inspect(args)),
        "client-live" => live::sample(args),
        "client-plugins" => plugins::settings(args),
        "client-bridge" => bridge::apply(args),
        "official-import" => import::run(args),
        "bridge-resolve" => {
            let purpose = args.get("Purpose").unwrap_or("solver");
            ensure!(matches!(purpose, "solver" | "runtime"), "桥工具用途无效。");
            let dir = directory(args.req("GameDir")?).context("请先选择可验证的游戏目录。")?;
            let (path, _) = resolve(args.repo(), &dir, purpose)?;
            Ok(json!({"path":path_text(&path)}))
        }
        _ => bail!("未知客户端操作。"),
    }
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

use crate::backend::safe_path as local_drive;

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
        None => &bridge::record(&bridge::install(args)),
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

fn inspect(args: &Args) -> Value {
    let doc = bridge::record(&bridge::install(args));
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
    let (compatibility, mismatch) =
        match (status, pc.as_deref().ok(), doc["clientVersion"].as_str()) {
            ("unverified", _, _) => (
                "组件或记录不匹配，暂停使用。先修复原客户端，再重新核验。".to_string(),
                false,
            ),
            ("clean", _, _) => ("当前为原版，已核对客户端签名和桥文件状态。".into(), false),
            (_, None, _) => ("尚未读到游戏版本，不能判断适用性。".into(), false),
            (_, Some(current), Some(recorded))
                if regex::Regex::new(r"^[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,5}$")
                    .unwrap()
                    .is_match(recorded) =>
            {
                if current == recorded {
                    (
                        format!("已装文件与 PC {current} 的安装记录匹配；仍须核对本次启动结果。"),
                        false,
                    )
                } else {
                    (
                        format!(
                            "版本不匹配：记录为 PC {recorded}，当前为 PC {current}。请勿沿用旧版。"
                        ),
                        true,
                    )
                }
            }
            (_, Some(_), _) => ("已安装的桥文件与安装记录一致。".into(), false),
        };
    let plugins = plugins::summary(dir);
    let plugin_tool = bridge::resolve(args.repo(), dir, "plugins");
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
        "pluginToolIssue":plugin_tool.err().map(|error|format!("{error:#}")),
        "canBuildBridge":args.repo().join("tools/il2cpp/bridge/Cargo.toml").is_file(),
        "bridgeArtifact":bridge_artifact, "bridgeCompatibility":compatibility, "bridgeVersionMismatch":mismatch,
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
    use super::official_observation::Block;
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
    use super::official_observation::Block;
    // Static installation evidence is checked first. An old receipt cannot be
    // mistaken for an active producer, even if a game process is running.
    let receipt = bridge::record(&repo.join("tools/il2cpp/bridge/loader/install.state.json"));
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
    let (cli, _) =
        bridge::resolve(repo, &game, "official-observation").map_err(|_| Block::UpdateBridge)?;
    Ok((cli, *pid))
}

pub(super) fn official_observation_output(cli: &Path, args: &[&str]) -> Result<Vec<u8>> {
    use super::official_observation::{Block, bridge_failure};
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
