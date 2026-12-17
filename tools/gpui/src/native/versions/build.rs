use std::{
    env, fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
};

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::{Value, json};

use super::{GROUPS, STORE, Tool, digest, no_links, write};
use crate::{backend, path_text};

pub(super) fn valid_version(version: &str) -> bool {
    static VERSION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.+-]+)?$").unwrap());
    VERSION.is_match(version)
}

pub(super) fn valid_commit(commit: &str) -> bool {
    matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn source(repo: &Path) -> (Option<String>, bool) {
    let git = |args: &[&str]| {
        let out = backend::command(Path::new("git.exe"), repo)
            .arg("-c")
            .arg(format!(
                "safe.directory={}",
                path_text(repo).replace('\\', "/")
            ))
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let commit = git(&["rev-parse", "--verify", "HEAD"]).filter(|s| valid_commit(s));
    let dirty = commit.is_none()
        || git(&["status", "--porcelain", "--untracked-files=normal"])
            .is_none_or(|s| !s.is_empty());
    (commit, dirty)
}

pub(super) fn stamp_path(repo: &Path, id: &str, sha256: &str) -> PathBuf {
    repo.join(STORE)
        .join("stamps")
        .join(id)
        .join(format!("{sha256}.json"))
}

pub(super) fn sidecar(path: &Path) -> PathBuf {
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".version.json");
    sidecar.into()
}

fn stamp(repo: &Path, tool: &Tool, version: &str, commit: Option<&str>, dirty: bool) -> Result<()> {
    let path = tool.installed(repo);
    no_links(&path)?;
    let (hash, size) = digest(&path)?;
    let stamp = json!({
        "schema":1, "id":tool.id, "sha256":hash, "size":size, "version":version,
        "commit":commit, "dirty":dirty, "builtAt":chrono::Utc::now().to_rfc3339()
    });
    write(&stamp_path(repo, tool.id, &hash), &stamp)?;
    write(&sidecar(&path), &stamp)
}

pub(super) fn run(repo: &Path, kind: &str) -> Result<Value> {
    ensure!(
        repo.join("Cargo.toml").is_file(),
        "请从完整源码目录构建服务与工具。"
    );
    let rust = repo.join("tmp/rust");
    let bin = rust.join("cargo/bin");
    let mut cargo = backend::command(&bin.join("cargo.exe"), repo);
    cargo.args([
        "build",
        "--offline",
        "--locked",
        "--message-format=json-render-diagnostics",
    ]);
    match kind {
        "tools" => cargo.args([
            "-p",
            "dtnext-bin",
            "-p",
            "dtnext-base-plan",
            "-p",
            "dtnext-planner",
            "-p",
            "data-package",
            "--bin",
            "dtnext",
            "--bin",
            "dtnext-base-plan",
            "--bin",
            "dtnext-planner",
            "--bin",
            "data-package",
        ]),
        "client-bridge" => cargo.args(["-p", "il2cpp-bridge", "--lib", "--bin", "il2cpp-bridge"]),
        _ => bail!("未知构建目标"),
    };
    // 主工作区使用仓库内的 GNU 工具链，不继承桌面 MSVC 工作区的编译覆盖项。
    for key in [
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_TARGET",
    ] {
        cargo.env_remove(key);
    }
    let mut paths = vec![
        PathBuf::from(path_text(&bin)),
        PathBuf::from(r"D:\Program Files\msys64\mingw64\bin"),
    ];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    cargo
        .env("PATH", env::join_paths(paths)?)
        .env("CARGO_HOME", path_text(&rust.join("cargo")))
        .env("RUSTUP_HOME", path_text(&rust.join("rustup")))
        .env("CARGO_TARGET_DIR", path_text(&repo.join("target")));
    backend::scratch_environment(&mut cargo, &backend::subdirs(repo, &["tmp", "temp"])?);
    let (before, mut dirty) = source(repo);
    let mut child = cargo
        .stdout(Stdio::piped())
        .spawn()
        .context("无法启动项目本地 Cargo，请检查开发工具链")?;
    let reader = BufReader::new(child.stdout.take().context("无法读取 Cargo 输出")?);
    let mut artifacts = Vec::new();
    for line in reader.lines() {
        let line = line?;
        let Ok(event) = serde_json::from_str::<Value>(&line) else {
            eprintln!("{line}");
            continue;
        };
        if let Some(message) = event["message"]["rendered"].as_str() {
            eprint!("{message}");
        }
        if event["reason"] != "compiler-artifact" || event["fresh"] != false {
            continue;
        }
        let Some(version) = event["package_id"]
            .as_str()
            .and_then(|id| id.rsplit(['@', '#']).next())
            .filter(|s| valid_version(s))
        else {
            continue;
        };
        for path in event["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let path = Path::new(path);
            let Some(tool) = GROUPS.iter().flat_map(|g| g.tools).find(|tool| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case(tool.name))
            }) else {
                continue;
            };
            // 只标记这次实际重建且位于预期路径的文件。
            if fs::canonicalize(path).is_ok_and(|p| p == tool.installed(repo)) {
                artifacts.push((tool, version.to_owned()));
            }
        }
    }
    ensure!(child.wait()?.success(), "构建失败，请查看本次构建日志。");
    if kind == "client-bridge" {
        dtnext_client_bridge::build_proxy(repo)?;
    }
    if !artifacts.is_empty() {
        let (after, changed) = source(repo);
        dirty |= changed || before != after;
        let commit = before.filter(|id| Some(id) == after.as_ref());
        for (tool, version) in artifacts {
            if let Err(error) = stamp(repo, tool, &version, commit.as_deref(), dirty) {
                eprintln!(
                    "未能标注 {} 的构建来源，版本目录仍显示文件指纹。{error:#}",
                    tool.id
                );
            }
        }
    }
    Ok(Value::Null)
}
