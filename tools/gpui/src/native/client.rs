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

fn local_drive(path: &Path) -> bool {
    let text = path_text(path);
    matches!(
        text.as_bytes(),
        [b'D'..=b'Z' | b'd'..=b'z', b':', b'\\' | b'/', ..]
    )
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

fn candidates(args: &Args) -> (Vec<PathBuf>, &'static str) {
    if let Some(input) = args.get("GameDir").filter(|s| !s.is_empty()) {
        return (directory(input).into_iter().collect(), "手动选择");
    }
    let record = bridge::record(&bridge::install(args));
    if let Some(known) = record["gameDir"].as_str().and_then(directory) {
        return (vec![known], "现有客户端安装记录");
    }
    let groups: [(&str, fn() -> Vec<PathBuf>); 3] = [
        ("运行中的游戏", running),
        ("鹰角启动器安装记录", windows::registered),
        ("常见安装目录", windows::common),
    ];
    for (source, hints) in groups {
        let mut seen = BTreeSet::new();
        let mut found = BTreeMap::new();
        for hint in hints()
            .into_iter()
            .filter(|x| seen.insert(x.clone()))
            .take(100)
        {
            let base = path_text(&hint);
            let base = Path::new(base.trim().trim_matches('"'));
            for suffix in ["", "games/Arknights", "Arknights"] {
                let path = if suffix.is_empty() {
                    base.to_owned()
                } else {
                    base.join(suffix)
                };
                if let Some(dir) = directory(&path_text(&path)) {
                    found.insert(path_text(&dir).to_lowercase(), dir);
                }
            }
        }
        if !found.is_empty() {
            return (found.into_values().collect(), source);
        }
    }
    (Vec::new(), "")
}

pub(super) fn game(args: &Args) -> Result<PathBuf> {
    let (mut paths, _) = candidates(args);
    ensure!(
        paths.len() == 1,
        "未唯一识别到签名通过的非 C 盘国服游戏，请选择目录。"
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
    let (paths, source) = candidates(args);
    let [dir] = paths.as_slice() else {
        if source == "手动选择" {
            return json!({"found":false,"message":"请选择非 C 盘的完整国服安装目录。游戏主程序须通过鹰角签名检查。"});
        }
        let message = if paths.is_empty() {
            "未找到国服 PC 客户端，请选择游戏目录。"
        } else {
            "找到多个安装，请选择要使用的游戏。"
        };
        return json!({"found":false,"candidates":paths,"message":message});
    };
    let pc = version(dir);
    let res = installed_resource(args.repo(), dir);
    let missing = res
        .as_ref()
        .err()
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let install = bridge::install(args);
    let doc = bridge::record(&install);
    let status = bridge::bridge_status_at(&install, dir);
    let bridge_artifact = bridge::artifact(args.repo(), status, &doc);
    let plugins = plugins::summary(dir);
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
        "bridgeStatus":status, "bridge":bridge::inventory(args.repo(),dir,status),
        "bridgeArtifact":bridge_artifact,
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
