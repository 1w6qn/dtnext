use super::{Args, installed_resource, os};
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
mod windows;

pub(super) use bridge::{bridge_status, bridge_status_at, resolve};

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
