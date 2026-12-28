use super::{
    Args, fs, game, matches_game, os,
    tool::{self, Purpose},
    version,
};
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
    let data = tool::live_output(cli, &["--quiet", "raw", &request.to_string()])?;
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
        1 => match tool::resolve(
            args.repo(),
            dir.context("游戏目录不可用")?,
            Purpose::Runtime,
        ) {
            Err(e) => unavailable(&e.to_string()),
            Ok(tool) => match state(&tool) {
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
