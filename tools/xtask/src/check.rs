use crate::{cargo, contract, execute, gui, tool};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    env,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn changed_files() -> Result<Vec<String>> {
    let mut files = Vec::new();
    // 重命名按删除和新增处理，跨包移动时两端都要检查。
    for args in [
        &["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ] {
        let output = crate::git(args).context("无法读取 Git 改动，请显式指定检查目标。")?;
        files.extend(
            String::from_utf8(output)?
                .split_terminator('\0')
                .map(str::to_owned),
        );
    }
    Ok(files)
}

#[derive(Default)]
struct WorkspacePackages {
    members: HashMap<PathBuf, String>,
    dependents: HashMap<PathBuf, BTreeSet<String>>,
}

fn workspace_packages(cache: &mut Option<WorkspacePackages>) -> Result<&WorkspacePackages> {
    if let Some(packages) = cache {
        return Ok(packages);
    }
    let output = cargo()?
        .args([
            "metadata",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()?;
    ensure!(
        output.status.success(),
        "无法读取 Cargo 工作区。\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let root = metadata["workspace_root"]
        .as_str()
        .context("缺少工作区路径")?;
    let mut packages = WorkspacePackages::default();
    for package in metadata["packages"]
        .as_array()
        .context("缺少工作区包列表")?
    {
        let name = package["name"].as_str().context("缺少 Cargo 包名")?;
        let manifest = package["manifest_path"]
            .as_str()
            .context("缺少 Cargo 清单路径")?;
        let relative = Path::new(manifest).strip_prefix(root)?;
        packages
            .members
            .insert(relative.to_owned(), name.to_owned());
        for dependency in package["dependencies"]
            .as_array()
            .context("缺少 Cargo 依赖列表")?
        {
            let Some(path) = dependency["path"].as_str() else {
                continue;
            };
            if let Ok(dir) = Path::new(path).strip_prefix(root) {
                packages
                    .dependents
                    .entry(dir.join("Cargo.toml"))
                    .or_default()
                    .insert(name.to_owned());
            }
        }
    }
    Ok(cache.insert(packages))
}

fn target_path(target: &str) -> Result<String> {
    let target = target.replace('\\', "/");
    if !target.contains('/') {
        return Ok(tool(&target).map_or(target, |t| t.package.to_owned()));
    }
    let path = Path::new(&target)
        .canonicalize()
        .with_context(|| format!("路径不存在「{target}」。"))?;
    Ok(path
        .strip_prefix(Path::new(".").canonicalize()?)
        .with_context(|| format!("路径在仓库外「{target}」。"))?
        .to_string_lossy()
        .replace('\\', "/"))
}

#[derive(Default, PartialEq)]
struct Checks {
    workspace: bool,
    gui: bool,
    contracts: bool,
    packages: BTreeSet<String>,
    dependents: BTreeSet<String>,
    manifests: BTreeSet<String>,
}

impl Checks {
    fn select(files: &[String], explicit: bool, dependents: bool) -> Result<Self> {
        let mut checks = Checks::default();
        let mut workspace = None;
        for target in files {
            let file = if explicit {
                target_path(target)?
            } else {
                target.clone()
            };
            let path = Path::new(&file);
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext, "md" | "txt" | "rst") {
                continue;
            }
            if file == "contract-gen"
                || path.starts_with("contracts")
                || path.starts_with("tools/contract-gen")
            {
                checks.contracts = true;
                if dependents && path.starts_with("contracts") {
                    checks.packages.insert("dtnext-contract".into());
                }
                continue;
            }
            if file == "crates/dtnext-contract/src/generated.rs" {
                checks.contracts = true;
            }
            if matches!(
                file.as_str(),
                "Cargo.toml" | "Cargo.lock" | ".cargo/config.toml" | "workspace"
            ) {
                checks.workspace = true;
                continue;
            }
            if matches!(file.as_str(), "gui" | "dtnext-gpui") || path.starts_with("tools/gpui") {
                checks.gui = true;
                continue;
            }
            if file == "xtask" || path.starts_with("tools/xtask") {
                if path.starts_with("tools/xtask/src/shared") || file == "tools/xtask/catalog.json"
                {
                    checks.gui = true;
                }
                checks.manifests.insert("tools/xtask/Cargo.toml".into());
                continue;
            }
            if !explicit && !path.starts_with("tools") && !path.starts_with("crates") {
                continue;
            }
            let members = &workspace_packages(&mut workspace)?.members;
            if explicit && members.values().any(|name| name == &file) {
                checks.packages.insert(file);
                continue;
            }
            // 嵌套工具可能有独立清单，取最近的祖先包。
            let manifest = path
                .ancestors()
                .take_while(|dir| dir.starts_with("tools") || dir.starts_with("crates"))
                .map(|dir| dir.join("Cargo.toml"))
                .find(|candidate| candidate.is_file());
            if let Some(manifest) = manifest {
                if let Some(package) = members.get(&manifest) {
                    checks.packages.insert(package.clone());
                } else {
                    checks
                        .manifests
                        .insert(manifest.to_string_lossy().replace('\\', "/"));
                }
            } else {
                ensure!(
                    !explicit,
                    "无法识别检查目标「{file}」。请指定 Cargo 包、工具 ID 或源码路径。"
                );
            }
        }
        if dependents && (checks.workspace || !checks.packages.is_empty()) {
            let workspace = workspace_packages(&mut workspace)?;
            if checks.workspace {
                checks.packages.extend(workspace.members.values().cloned());
            } else {
                for (manifest, package) in &workspace.members {
                    if !checks.packages.contains(package) {
                        continue;
                    }
                    if let Some(callers) = workspace.dependents.get(manifest) {
                        checks
                            .dependents
                            .extend(callers.difference(&checks.packages).cloned());
                    }
                }
            }
        }
        Ok(checks)
    }

    fn run(&self, offline: bool, plan: bool) -> Result<()> {
        if self == &Self::default() {
            println!("没有匹配的检查项。");
            return Ok(());
        }
        if self.contracts {
            let mut args = vec!["--check".to_owned()];
            if offline {
                args.push("--offline".to_owned());
            }
            if plan {
                args.push("--plan".to_owned());
            }
            contract(&args)?;
        }
        let check = |manifest: Option<&str>| -> Result<Command> {
            let host = manifest == Some("tools/xtask/Cargo.toml");
            let mut cmd = if host {
                Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            } else {
                cargo()?
            };
            cmd.arg("check");
            if host {
                cmd.arg("--locked");
            }
            if offline {
                cmd.arg("--offline");
            }
            if let Some(path) = manifest {
                cmd.arg("--manifest-path").arg(path);
            }
            Ok(cmd)
        };
        if self.workspace || !self.packages.is_empty() {
            let mut cmd = check(None)?;
            if self.workspace {
                cmd.arg("--workspace");
            } else {
                for package in self.packages.union(&self.dependents) {
                    cmd.arg("-p").arg(package);
                }
            }
            execute(&mut cmd, plan)?;
        }
        for manifest in &self.manifests {
            execute(&mut check(Some(manifest))?, plan)?;
        }
        if self.gui {
            gui::check(offline, plan)?;
        }
        Ok(())
    }
}

pub(crate) fn package_impact(
    files: &[String],
    explicit: bool,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let checks = Checks::select(files, explicit, true)?;
    Ok((checks.packages, checks.dependents))
}

#[derive(clap::Parser)]
#[command(bin_name = "cargo xtask check", no_binary_name = true)]
struct Options {
    /// 只列出检查命令
    #[arg(long)]
    plan: bool,
    /// 离线运行 Cargo
    #[arg(long)]
    offline: bool,
    /// 共享接口变化时额外检查根工作区内直接依赖这些包的调用方，只扩展一层
    #[arg(long)]
    dependents: bool,
    /// 包名、工具 ID 或源码路径。缺省按 HEAD 及未跟踪文件选择
    targets: Vec<String>,
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    use clap::Parser;
    let mut options = Options::parse_from(args);
    let explicit = !options.targets.is_empty();
    if !explicit {
        options.targets = changed_files()?;
    }
    Checks::select(&options.targets, explicit, options.dependents)?
        .run(options.offline, options.plan)
}
