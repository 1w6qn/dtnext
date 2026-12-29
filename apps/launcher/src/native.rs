//! 后台任务复用桌面可执行文件。每个任务独占自己的标准流、进程生命周期和工作目录。
pub(crate) mod checkin;
mod client;
mod history;
mod launch;
mod manage;
pub(crate) use client::BridgeStatus;
pub(crate) use manage::Session;
pub(crate) mod official;
pub(crate) mod os;
mod update;
pub(crate) mod versions;

use crate::{backend, path_text};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

pub(super) const JOB: &str = "--desktop-job";

struct Args {
    root: PathBuf,
    options: BTreeMap<String, Option<String>>,
}

impl Args {
    fn parse(root: PathBuf, mut args: impl Iterator<Item = String>) -> Result<Self> {
        let mut options = BTreeMap::new();
        while let Some(token) = args.next() {
            let key = token
                .strip_prefix('-')
                .context("任务参数格式错误")?
                .to_ascii_lowercase();
            ensure!(
                !key.is_empty() && !options.contains_key(&key),
                tr_format!("无效或重复的参数 {token}", "Invalid or duplicate argument {token}")
            );
            let value = match key.as_str() {
                "verify"
                | "connectiononly"
                | "checkonly"
                | "requireinstalledresourcematch"
                | "initialmaterialization"
                | "rewards"
                | "usestartingroster" => None,
                _ => Some(args.next().with_context(|| {
                    tr_format!("缺少 {token} 的值", "Missing value for {token}")
                })?),
            };
            options.insert(key, value);
        }
        Ok(Self { root, options })
    }

    fn repo(&self) -> &Path {
        &self.root
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.options.get(&key.to_ascii_lowercase())?.as_deref()
    }
    fn req(&self, key: &str) -> Result<&str> {
        self.get(key)
            .with_context(|| tr_format!("桌面任务缺少参数 {key}", "Missing desktop task argument {key}"))
    }
    fn flag(&self, key: &str) -> bool {
        matches!(self.options.get(&key.to_ascii_lowercase()), Some(None))
    }
}

type Job = fn(&Args) -> Result<Value>;

fn job(name: &str) -> Option<Job> {
    match name {
        "client-action" => Some(launch::run),
        "client-remote" => Some(launch::launch_remote),
        "history" => Some(history::run),
        "tool-versions" => Some(versions::run),
        "maintenance" => Some(versions::maintenance),
        _ => client::job(name).or_else(|| manage::job(name)),
    }
}

fn execute() -> Result<Value> {
    let mut tokens = std::env::args().skip(2);
    let name = tokens.next().context("缺少桌面任务名")?;
    if name == "desktop-update" {
        return update::run(tokens);
    }
    let root = crate::find_repo()?;
    crate::window::load_locale(&root);
    let args = Args::parse(root, tokens)?;
    let run = job(&name).context("未知桌面任务")?;
    run(&args)
}

pub(super) fn entry() -> i32 {
    let result = execute().and_then(|value| {
        let mut out = std::io::stdout().lock();
        serde_json::to_writer(&mut out, &value)?;
        writeln!(out)?;
        Ok(())
    });
    if let Err(error) = result {
        if error.is::<manage::MissingSnapshot>() {
            return 3;
        }
        eprintln!(
            "DTNEXT-ERROR {}",
            dtnext_log::sanitize(&crate::window::error_text(&error)).replace(['\r', '\n'], " ")
        );
        1
    } else {
        0
    }
}

fn installed_resource(repo: &Path, game: &Path) -> Result<String> {
    let program = backend::tool_binary(repo, "data-package")?;
    let result = backend::command(&program, repo)
        .args(["inspect-installed", "--game-dir"])
        .arg(path_text(game))
        .output()?;
    ensure!(
        result.status.success(),
        "资源包工具未能读取当前安装的资源版本，请重新检测游戏安装。"
    );
    let doc: Value = dtnext_json::from_slice(&result.stdout)?;
    Ok(doc["resVersion"]
        .as_str()
        .filter(|s| crate::history_key(s))
        .context("资源包工具返回的版本无效")?
        .to_owned())
}

pub(crate) fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("目标缺少上级目录")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn with_plugin_lock<T>(path: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    // 沿用命令行启动器的锁名，避免同时切服和保存插件配置造成覆盖。
    let key = Sha256::digest(path_text(path).to_uppercase().as_bytes());
    let _lock = os::mutex(
        &format!(r"Local\DoctorateNext.PluginConfig.{key:x}"),
        15_000,
    )?;
    f()
}
