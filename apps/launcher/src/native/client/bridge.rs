use super::{Args, backend, fs, os, path_text, same_path, windows};
use anyhow::{Context, Result, bail, ensure};
use dtnext_client_bridge::{BRIDGE_NAME, ORIGINAL_NAME, PROXY_NAME, default_state_path};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Clean,
    Registered,
    Unverified,
}

const FILES: [(&str, &str); 3] = [
    (PROXY_NAME, "proxySha256"),
    (ORIGINAL_NAME, "originalSha256"),
    (BRIDGE_NAME, "bridgeSha256"),
];

pub(in crate::native) fn install_path(args: &Args) -> PathBuf {
    args.get("InstallStatePath")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_state_path(args.repo()))
}

pub(super) fn record(path: &Path) -> Value {
    if !os::plain(path) || !path.is_file() {
        return Value::Null;
    }
    backend::read_json(path, 64 << 10).unwrap_or_default()
}

pub(super) fn sha(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(in crate::native) fn bridge_status(repo: &Path, game: &Path) -> Status {
    bridge_status_at(&default_state_path(repo), game)
}

pub(in crate::native) fn bridge_status_at(install: &Path, game: &Path) -> Status {
    status(game, &record(install))
}

pub(super) fn status(game: &Path, doc: &Value) -> Status {
    for name in FILES.iter().map(|p| p.0).chain(["dtnext-plugins.json"]) {
        let path = game.join(name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() && os::plain(&path) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Status::Unverified,
        }
    }
    if !game.join(ORIGINAL_NAME).exists()
        && !game.join(BRIDGE_NAME).exists()
        && !game.join("dtnext-plugins.json").exists()
        && windows::signed_by(&game.join(PROXY_NAME), "Microsoft Corporation")
    {
        return Status::Clean;
    }
    if !doc["gameDir"]
        .as_str()
        .is_some_and(|s| same_path(Path::new(s), game))
    {
        return Status::Unverified;
    }
    for (name, field) in FILES {
        let Some(expected) = doc[field].as_str() else {
            return Status::Unverified;
        };
        if expected.len() != 64
            || !sha(&game.join(name)).is_ok_and(|h| h.eq_ignore_ascii_case(expected))
        {
            return Status::Unverified;
        }
    }
    Status::Registered
}

pub(super) fn artifact(repo: &Path, status: Status, doc: &Value) -> Value {
    let bridge_dll = backend::tool_binary(repo, "bridge-dll").ok();
    let update_available = bridge_dll
        .as_ref()
        .filter(|path| path.is_file() && os::plain(path))
        .and_then(|path| {
            if status != Status::Registered {
                return fs::File::open(path).ok().map(|_| false);
            }
            let installed = doc["bridgeSha256"].as_str()?;
            Some(!sha(path).ok()?.eq_ignore_ascii_case(installed))
        });
    let proxy = dtnext_client_bridge::default_proxy_path(repo);
    let proxy_ready = fs::symlink_metadata(&proxy).is_ok_and(|meta| {
        meta.is_file() && meta.len() > 0 && meta.len() <= 128 << 20 && os::plain(&proxy)
    });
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
    let game = super::directory(args.req("GameDir")?).context("请选择可验证的游戏目录。")?;
    let repo = args.repo();
    let bridge_dll = match args.get("BridgeDll").filter(|value| !value.is_empty()) {
        Some(path) => backend::local(path)?,
        None => backend::tool_binary(repo, "bridge-dll")?,
    };
    ensure!(
        bridge_dll.is_file() && os::plain(&bridge_dll),
        "缺少客户端桥 DLL，请在客户端检测结果中构建本地组件，或修复桌面包。"
    );
    let state = install_path(args);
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
    value["status"] = json!(Status::Registered);
    Ok(value)
}
