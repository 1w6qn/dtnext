use super::{backend, bridge, os, path_text};
use anyhow::{Context, Result, bail, ensure};
use dtnext_client_bridge::{BRIDGE_NAME, default_state_path};
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Purpose {
    Solver,
    Runtime,
    OfficialObservation,
}

impl Purpose {
    fn command(self) -> &'static str {
        match self {
            Self::Solver => "client-solver",
            Self::Runtime => "lua-eval",
            Self::OfficialObservation => "safe-network",
        }
    }
}

pub(super) struct Tool {
    pub path: PathBuf,
    pub schema: Value,
}

impl Tool {
    pub fn plugins(repo: &Path) -> Result<Self> {
        find(repo, None)
    }

    pub fn validate(&self, path: &Path) -> Result<usize> {
        output(
            &self.path,
            &["plugin-config", "--check", &path_text(path)],
            Mode::Offline,
        )
        .ok()
        .and_then(|b| dtnext_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["plugins"].as_object().map(|p| p.len()))
        .context("插件配置未通过客户端桥的校验，未改写配置。")
    }
}

struct Installed<'a> {
    purpose: Purpose,
    digest: &'a str,
}

pub(super) fn resolve(repo: &Path, game: &Path, purpose: Purpose) -> Result<PathBuf> {
    let doc = bridge::record(&default_state_path(repo));
    ensure!(
        bridge::status(game, &doc) == bridge::Status::Registered,
        "所选客户端桥未通过安装记录校验，未发送请求。"
    );
    let digest = doc["bridgeSha256"].as_str().context("缺少已安装桥的摘要")?;
    Ok(find(repo, Some(Installed { purpose, digest }))?.path)
}

fn find(repo: &Path, installed: Option<Installed<'_>>) -> Result<Tool> {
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
        if let Some(required) = &installed {
            let dll = path.with_file_name(BRIDGE_NAME);
            if !dll.is_file()
                || !os::plain(&dll)
                || !bridge::sha(&dll).is_ok_and(|h| h.eq_ignore_ascii_case(required.digest))
            {
                continue;
            }
        }
        match probe(&path, installed.as_ref().map(|r| r.purpose)) {
            Ok(schema) => return Ok(Tool { path, schema }),
            Err(error) => probe_error = Some(error),
        }
    }
    if installed.is_none() {
        if let Some(error) = probe_error {
            return Err(error.context("插件配置工具不可用"));
        }
        bail!("缺少插件配置工具 il2cpp-bridge.exe。");
    }
    bail!("没有找到与已安装 DLL 配套且支持本功能的桥工具，请一并更新客户端桥与命令行工具。")
}

fn probe(cli: &Path, purpose: Option<Purpose>) -> Result<Value> {
    let help = String::from_utf8(output(cli, &["--help"], Mode::Offline)?)?;
    let has = |cmd| {
        help.lines()
            .any(|s| s.starts_with(char::is_whitespace) && s.split_whitespace().next() == Some(cmd))
    };
    ensure!(
        has("plugin-config") && purpose.is_none_or(|p| has(p.command())),
        "桥工具未提供所需命令"
    );
    let schema: Value = dtnext_json::from_slice(&output(cli, &["plugin-config"], Mode::Offline)?)?;
    ensure!(
        schema["version"] == 1
            && schema["plugins"]["local-service"]["historyResources"]["type"] == "bool",
        "桥工具配置版本不受支持"
    );
    if purpose.is_none() {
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

enum Mode {
    Offline,
    Live,
}

pub(super) fn live_output(cli: &Path, args: &[&str]) -> Result<Vec<u8>> {
    output(cli, args, Mode::Live)
}

// 仅离线能力检查允许结束超时工具。实时查询可能已经到达桥，不重发。
fn output(cli: &Path, args: &[&str], mode: Mode) -> Result<Vec<u8>> {
    let mut child = backend::command(cli, cli.parent().context("桥工具目录无效")?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdout.take().context("无法读取桥工具输出")?;
    let (limit, timeout) = match mode {
        Mode::Offline => (512 << 10, Duration::from_secs(3)),
        Mode::Live => (16 << 20, Duration::from_secs(2)),
    };
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        (&mut pipe).take(limit + 1).read_to_end(&mut bytes)?;
        std::io::copy(&mut pipe, &mut std::io::sink())?;
        Ok::<_, std::io::Error>(bytes)
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            if matches!(mode, Mode::Offline) {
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
