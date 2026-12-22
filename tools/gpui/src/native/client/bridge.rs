use super::{Args, backend, fs, os, path_text, same_path, windows};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

const RECORD: &str = "tools/il2cpp/bridge/loader/install.state.json";
const FILES: [(&str, &str); 3] = [
    ("d3dcompiler_47.dll", "proxySha256"),
    ("d3dcompiler_47_orig.dll", "originalSha256"),
    ("il2cpp_bridge.dll", "bridgeSha256"),
];

pub(super) fn install(args: &Args) -> PathBuf {
    args.get("InstallStatePath")
        .map(PathBuf::from)
        .unwrap_or_else(|| args.repo().join(RECORD))
}

pub(super) fn record(path: &Path) -> Value {
    if !os::plain(path) || !path.is_file() {
        return Value::Null;
    }
    backend::read_json(path, 64 << 10).unwrap_or_default()
}

fn sha(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(in crate::native) fn bridge_status(repo: &Path, game: &Path) -> &'static str {
    bridge_status_at(&repo.join(RECORD), game)
}

pub(in crate::native) fn bridge_status_at(install: &Path, game: &Path) -> &'static str {
    status(game, &record(install))
}

pub(super) fn status(game: &Path, doc: &Value) -> &'static str {
    for name in FILES.iter().map(|p| p.0).chain(["dtnext-plugins.json"]) {
        let path = game.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && os::plain(&path) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return "unverified",
        }
    }
    if !game.join(FILES[1].0).exists()
        && !game.join(FILES[2].0).exists()
        && !game.join("dtnext-plugins.json").exists()
        && windows::signed_by(&game.join(FILES[0].0), "Microsoft Corporation")
    {
        return "clean";
    }
    if !doc["gameDir"]
        .as_str()
        .is_some_and(|s| same_path(Path::new(s), game))
    {
        return "unverified";
    }
    for (name, field) in FILES {
        let Some(expected) = doc[field].as_str() else {
            return "unverified";
        };
        if expected.len() != 64
            || !sha(&game.join(name)).is_ok_and(|h| h.eq_ignore_ascii_case(expected))
        {
            return "unverified";
        }
    }
    "registered"
}

pub(super) fn artifact(repo: &Path, status: &str, doc: &Value) -> Value {
    let bridge_dll = backend::tool_binary(repo, "bridge-dll").ok();
    let update_available = bridge_dll
        .as_ref()
        .filter(|path| path.is_file() && os::plain(path))
        .and_then(|path| {
            if status != "registered" {
                return fs::File::open(path).ok().map(|_| false);
            }
            let installed = doc["bridgeSha256"].as_str()?;
            Some(!sha(path).ok()?.eq_ignore_ascii_case(installed))
        });
    let proxy = dtnext_client_bridge::default_proxy_path(repo);
    let proxy_ready = fs::symlink_metadata(&proxy)
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= 128 << 20 && os::plain(&proxy));
    json!({
        "bridgeDll": bridge_dll.as_deref().map(path_text),
        "bridgeReady": update_available.is_some(),
        "proxyDll": path_text(&proxy),
        "proxyReady": proxy_ready,
        "updateAvailable": update_available.unwrap_or(false),
    })
}

pub(super) fn apply(args: &Args) -> Result<Value> {
    let action = args.req("Action")?;
    let game = super::directory(args.req("GameDir")?)
        .context("请选择可验证的游戏目录。")?;
    let repo = args.repo();
    let bridge_dll = match args.get("BridgeDll").filter(|value| !value.is_empty()) {
        Some(path) => backend::local(path)?,
        None => backend::tool_binary(repo, "bridge-dll")?,
    };
    ensure!(
        bridge_dll.is_file() && os::plain(&bridge_dll),
        "缺少客户端桥 DLL，请在客户端检测结果中构建本地组件，或修复桌面包。"
    );
    let state = install(args);
    let outcome = match action {
        "install" => {
            let proxy_dll = match args.get("ProxyDll").filter(|value| !value.is_empty()) {
                Some(path) => backend::local(path)?,
                None => dtnext_client_bridge::default_proxy_path(repo),
            };
            ensure!(
                proxy_dll.is_file() && os::plain(&proxy_dll),
                "缺少代理加载器，请在客户端检测结果中构建本地组件，或修复桌面包。"
            );
            dtnext_client_bridge::install(&game, &bridge_dll, &proxy_dll, &state)?
        }
        "update" => dtnext_client_bridge::update(&game, &bridge_dll, &state)?,
        _ => bail!("未知的客户端桥操作"),
    };
    let mut value = serde_json::to_value(&outcome)?;
    value["status"] = json!("registered");
    Ok(value)
}

// 仅离线能力检查允许结束超时工具。实时查询可能已经到达桥，不重发。
pub(super) fn output(cli: &Path, args: &[&str], offline: bool) -> Result<Vec<u8>> {
    let mut child = backend::command(cli, cli.parent().context("桥工具目录无效")?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdout.take().context("无法读取桥工具输出")?;
    let limit = if offline { 512 << 10 } else { 16 << 20 };
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut pipe).take(limit + 1).read_to_end(&mut bytes)?;
        std::io::copy(&mut pipe, &mut std::io::sink())?;
        Ok::<_, std::io::Error>(bytes)
    });
    let start = Instant::now();
    let timeout = Duration::from_secs(if offline { 3 } else { 2 });
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            if offline {
                let _ = child.kill();
                let _ = child.wait();
            }
            bail!("桥工具未及时返回。");
        }
        thread::sleep(Duration::from_millis(15));
    };
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("桥工具输出异常"))??;
    ensure!(
        status.success() && bytes.len() as u64 <= limit,
        "桥工具检查失败。"
    );
    Ok(bytes)
}

fn probe(cli: &Path, purpose: &str) -> Result<Value> {
    let help = String::from_utf8(output(cli, &["--help"], true)?)?;
    let has = |cmd| {
        help.lines()
            .any(|s| s.starts_with(char::is_whitespace) && s.split_whitespace().next() == Some(cmd))
    };
    ensure!(
        has("plugin-config")
            && match purpose {
                "solver" => has("client-solver"),
                "runtime" => has("lua-eval"),
                "plugins" => true,
                _ => false,
            },
        "桥工具未提供所需命令"
    );
    let schema: Value = dtnext_json::from_slice(&output(cli, &["plugin-config"], true)?)?;
    ensure!(
        schema["version"] == 1
            && schema["plugins"]["local-service"]["historyResources"]["type"] == "bool",
        "桥工具配置版本不受支持"
    );
    if purpose == "plugins" {
        ensure!(
            schema["battleChildren"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()
                    && rows.iter().all(|row| ["id", "enabledKey"]
                        .iter()
                        .all(|&k| row[k].as_str().is_some_and(|s| !s.is_empty())))),
            "桥工具缺少战斗插件说明"
        );
    }
    Ok(schema)
}

pub(in crate::native) fn resolve(
    repo: &Path,
    game: &Path,
    purpose: &str,
) -> Result<(PathBuf, Value)> {
    let doc = (purpose != "plugins").then(|| record(&repo.join(RECORD)));
    if let Some(doc) = &doc {
        ensure!(
            status(game, doc) == "registered",
            "所选客户端桥未通过安装记录校验，未发送请求。"
        );
    }
    let bins = backend::tool_binary(repo, "bridge-cli")
        .ok()
        .into_iter()
        .chain([repo.join("target/client-service-build/debug/il2cpp-bridge.exe")]);
    let mut probe_error = None;
    for path in bins {
        if !path.is_file()
            || !os::plain(&path)
            || !path.canonicalize().is_ok_and(|p| p.starts_with(repo))
        {
            continue;
        }
        if let Some(doc) = &doc {
            let dll = path.with_file_name("il2cpp_bridge.dll");
            let expected = doc["bridgeSha256"].as_str().context("缺少已安装桥的摘要")?;
            if !dll.is_file()
                || !os::plain(&dll)
                || !sha(&dll).is_ok_and(|h| h.eq_ignore_ascii_case(expected))
            {
                continue;
            }
        }
        match probe(&path, purpose) {
            Ok(schema) => return Ok((path, schema)),
            Err(error) => probe_error = Some(error),
        }
    }
    if purpose == "plugins" {
        if let Some(error) = probe_error {
            return Err(error.context("插件配置工具不可用"));
        }
        bail!("缺少插件配置工具 il2cpp-bridge.exe。");
    }
    bail!("没有找到与已安装 DLL 配套且支持本功能的桥工具，请一并更新客户端桥与命令行工具。")
}
