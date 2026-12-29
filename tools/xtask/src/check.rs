mod workspace;

pub(crate) use workspace::WorkspacePackages;

use crate::{CargoOptions, cargo, execute, gui, tool};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, env, path::Path, process::Command};

pub(crate) fn changed_files() -> Result<Vec<String>> {
    let mut files = Vec::new();
    // 重命名按删除和新增处理，跨包移动时两端都要检查。
    for args in [
        &["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ] {
        let output = crate::git(args).context("无法读取 Git 改动，请显式指定检查目标。")?;
        files.extend(crate::command::git_paths(&output)?.map(str::to_owned));
    }
    Ok(files)
}

const XTASK: &str = "xtask";
const GUI: &str = "dtnext-gpui";
const XTASK_MANIFEST: &str = "tools/xtask/Cargo.toml";

pub(crate) const SOURCE_ROOTS: &[&str] =
    &["apps", "engine", "foundation", "protocol", "rules", "tools"];

pub(crate) fn source_path(path: &Path) -> bool {
    SOURCE_ROOTS.iter().any(|root| path.starts_with(root))
}

pub(crate) fn contract_input(path: &Path) -> bool {
    path.starts_with("protocol/endpoints")
        || (path.parent() == Some(Path::new("protocol"))
            && path.extension().is_some_and(|s| s == "json"))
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
            let normalized;
            let file = if explicit {
                normalized = target_path(target)?;
                normalized.as_str()
            } else {
                target.as_str()
            };
            checks.include(file, explicit, dependents, &mut workspace)?;
        }
        if dependents && (checks.workspace || !checks.packages.is_empty()) {
            checks.dependents = WorkspacePackages::load(&mut workspace)?
                .direct_dependents(&mut checks.packages, checks.workspace)?;
        }
        Ok(checks)
    }

    fn include(
        &mut self,
        file: &str,
        explicit: bool,
        dependents: bool,
        workspace: &mut Option<WorkspacePackages>,
    ) -> Result<()> {
        let path = Path::new(file);
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("md" | "txt" | "rst")
        ) {
            return Ok(());
        }
        match file {
            _ if explicit && SOURCE_ROOTS.contains(&file) => {
                let primary = WorkspacePackages::load(workspace)?;
                for (manifest, name) in &primary.members {
                    if manifest.starts_with(path) {
                        self.packages.insert(name.clone());
                    }
                }
                for (manifest, name) in [(gui::MANIFEST, GUI), (XTASK_MANIFEST, XTASK)] {
                    if Path::new(manifest).starts_with(path) {
                        self.packages.insert(name.into());
                    }
                }
                self.contracts |= matches!(file, "protocol" | "tools");
            }
            _ if file == "contract-gen" || path.starts_with("tools/contract-gen") => {
                self.contracts = true;
                self.packages.insert("contract-gen".into());
            }
            _ if contract_input(path) => {
                self.contracts = true;
                if dependents {
                    self.packages.insert("dtnext-contract".into());
                }
            }
            "Cargo.toml" | "Cargo.lock" if !explicit && path.is_file() => {
                if let Some(packages) = WorkspacePackages::load(workspace)?.local_changes(file)? {
                    self.contracts |= packages.contains("contract-gen");
                    self.packages.extend(packages);
                } else {
                    self.workspace = true;
                }
            }
            "Cargo.toml" | "Cargo.lock" | ".cargo/config.toml" | "workspace" => {
                self.workspace = true;
            }
            _ if file == GUI || path.starts_with("apps/launcher") => {
                self.packages.insert(GUI.into());
            }
            _ if file == XTASK || path.starts_with("tools/xtask") => {
                if path.starts_with("tools/xtask/src/shared") || file == "tools/xtask/catalog.json"
                {
                    self.packages.insert(GUI.into());
                }
                self.packages.insert(XTASK.into());
            }
            _ if explicit || source_path(path) => {
                self.contracts |= file == "protocol/contract/src/generated.rs";
                self.include_package(file, explicit, WorkspacePackages::load(workspace)?)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn include_package(
        &mut self,
        file: &str,
        explicit: bool,
        workspace: &WorkspacePackages,
    ) -> Result<()> {
        if explicit && workspace.members.values().any(|name| name == file) {
            self.packages.insert(file.to_owned());
            return Ok(());
        }
        // 嵌套工具可能有独立清单，取最近的祖先包。
        let manifest = Path::new(file)
            .ancestors()
            .take_while(|dir| source_path(dir))
            .map(|dir| dir.join("Cargo.toml"))
            .find(|candidate| candidate.is_file());
        if let Some(manifest) = manifest {
            if let Some(package) = workspace.members.get(&manifest) {
                self.packages.insert(package.clone());
            } else {
                self.manifests
                    .insert(manifest.to_string_lossy().replace('\\', "/"));
            }
        } else {
            ensure!(
                !explicit,
                "无法识别检查目标「{file}」。请指定 Cargo 包、工具 ID 或源码路径。"
            );
        }
        Ok(())
    }

    fn run(mut self, options: CargoOptions) -> Result<()> {
        if self == Self::default() {
            println!("没有匹配的检查项。");
            return Ok(());
        }
        self.packages.append(&mut self.dependents);
        if self.contracts {
            options.contract(&["--check"])?;
            self.packages.remove("contract-gen");
        }
        let gui = self.packages.remove(GUI);
        let xtask = self.packages.remove(XTASK);
        if self.workspace || !self.packages.is_empty() {
            let mut cmd = cargo_check(None, options)?;
            if self.workspace {
                cmd.arg("--workspace");
            } else {
                for package in self.packages {
                    cmd.arg("-p").arg(package);
                }
            }
            execute(&mut cmd, options.plan)?;
        }
        if xtask {
            execute(
                &mut cargo_check(Some(XTASK_MANIFEST), options)?,
                options.plan,
            )?;
        }
        for manifest in self.manifests {
            execute(&mut cargo_check(Some(&manifest), options)?, options.plan)?;
        }
        if gui {
            gui::check(options)?;
        }
        Ok(())
    }
}

fn cargo_check(manifest: Option<&str>, options: CargoOptions) -> Result<Command> {
    let host = manifest == Some(XTASK_MANIFEST);
    let mut cmd = if host {
        Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
    } else {
        cargo()?
    };
    cmd.arg("check");
    if host {
        cmd.arg("--locked");
    }
    options.add_offline(&mut cmd);
    if let Some(path) = manifest {
        cmd.arg("--manifest-path").arg(path);
    }
    Ok(cmd)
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
    #[command(flatten)]
    cargo: CargoOptions,
    /// 共享接口变化时追加一层直接依赖方，含独立的 xtask 和 GPUI 工作区
    #[arg(long)]
    dependents: bool,
    /// 包名、工具 ID、源码路径、顶层源码目录或 workspace。缺省按 HEAD 及未跟踪文件选择
    targets: Vec<String>,
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    use clap::Parser;
    let mut options = Options::parse_from(args);
    let explicit = !options.targets.is_empty();
    if !explicit {
        options.targets = changed_files()?;
    }
    Checks::select(&options.targets, explicit, options.dependents)?.run(options.cargo)
}
