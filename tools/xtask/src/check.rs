use crate::{cargo, contract, execute, gui, tool};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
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

const XTASK: &str = "xtask";
const GUI: &str = "dtnext-gpui";
const XTASK_MANIFEST: &str = "tools/xtask/Cargo.toml";

#[derive(Default)]
pub(crate) struct WorkspacePackages {
    members: HashMap<PathBuf, String>,
    dependents: HashMap<String, BTreeSet<String>>,
}

impl WorkspacePackages {
    fn read(&mut self, manifest: &str) -> Result<()> {
        let output = cargo()?
            .args([
                "metadata",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
                manifest,
            ])
            .output()?;
        ensure!(
            output.status.success(),
            "无法读取 Cargo 工作区 {manifest}。\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: Value = serde_json::from_slice(&output.stdout)?;
        let root = env::current_dir()?;
        for package in metadata["packages"]
            .as_array()
            .context("缺少工作区包列表")?
        {
            let name = package["name"].as_str().context("缺少 Cargo 包名")?;
            let path = package["manifest_path"]
                .as_str()
                .context("缺少 Cargo 清单路径")?;
            let relative = Path::new(path).strip_prefix(&root)?;
            self.members.insert(relative.to_owned(), name.to_owned());
            for dependency in package["dependencies"]
                .as_array()
                .context("缺少 Cargo 依赖列表")?
            {
                if dependency["path"]
                    .as_str()
                    .is_some_and(|p| Path::new(p).starts_with(&root))
                {
                    let target = dependency["name"].as_str().context("缺少 Cargo 依赖名")?;
                    self.dependents
                        .entry(target.into())
                        .or_default()
                        .insert(name.into());
                }
            }
        }
        Ok(())
    }

    fn include_tools(&mut self) -> Result<()> {
        self.read(XTASK_MANIFEST)?;
        self.read("tools/gpui/Cargo.toml")
    }

    fn local_changes(&self, file: &str) -> Result<Option<BTreeSet<String>>> {
        let before = String::from_utf8(crate::git(&["show", &format!("HEAD:{file}")])?)?;
        let after = std::fs::read_to_string(file)?.replace("\r\n", "\n");
        Ok(if file == "Cargo.toml" {
            self.added_members(&before, &after)
        } else {
            self.lock_changes(&before, &after)
        })
    }

    // 仅识别本仓库逐行列出的新增成员。移除成员、修改共享配置等仍检查整个工作区。
    fn added_members(&self, before: &str, after: &str) -> Option<BTreeSet<String>> {
        fn split(text: &str) -> Option<(&str, BTreeSet<&str>, &str)> {
            let (prefix, rest) = text.split_once("\nmembers = [\n")?;
            let (members, suffix) = rest.split_once("\n]")?;
            Some((prefix, members.lines().collect(), suffix))
        }
        let (head, old, tail) = split(before)?;
        let (prefix, new, suffix) = split(after)?;
        if head != prefix || tail != suffix || !old.is_subset(&new) {
            return None;
        }
        new.difference(&old)
            .map(|line| {
                let dir = line.trim().strip_prefix('"')?.strip_suffix("\",")?;
                self.members
                    .get(&Path::new(dir).join("Cargo.toml"))
                    .cloned()
            })
            .collect()
    }

    // 锁文件只改本地包的依赖列表时可按包检查。外部包的版本、特性统一等可能波及多个成员。
    fn lock_changes(&self, before: &str, after: &str) -> Option<BTreeSet<String>> {
        let mut old = before.split("\n[[package]]\n");
        let mut new = after.split("\n[[package]]\n");
        if old.next() != new.next() {
            return None;
        }
        let old = old.collect::<BTreeSet<_>>();
        let new = new.collect::<BTreeSet<_>>();
        old.symmetric_difference(&new)
            .map(|entry| {
                if entry.lines().any(|line| line.starts_with("source = ")) {
                    return None;
                }
                let name = entry
                    .lines()
                    .next()?
                    .strip_prefix("name = \"")?
                    .strip_suffix('"')?;
                self.members
                    .values()
                    .find(|member| *member == name)
                    .cloned()
            })
            .collect()
    }
}

fn workspace_packages(cache: &mut Option<WorkspacePackages>) -> Result<&mut WorkspacePackages> {
    if let Some(packages) = cache {
        return Ok(packages);
    }
    let mut packages = WorkspacePackages::default();
    packages.read("Cargo.toml")?;
    Ok(cache.insert(packages))
}

impl WorkspacePackages {
    pub(crate) fn all() -> Result<Self> {
        let mut workspace = Self::default();
        workspace.read("Cargo.toml")?;
        workspace.include_tools()?;
        Ok(workspace)
    }

    pub(crate) fn owner(&self, file: &str) -> Option<&str> {
        if file.starts_with("contracts/") {
            return Some("dtnext-contract");
        }
        Path::new(file).ancestors().skip(1).find_map(|dir| {
            self.members
                .get(&dir.join("Cargo.toml"))
                .map(String::as_str)
        })
    }

    pub(crate) fn dependency_counts(&self) -> BTreeMap<&str, (usize, usize)> {
        let mut counts = BTreeMap::new();
        for package in self.members.values() {
            let mut seen = BTreeSet::from([package]);
            let mut pending = vec![package];
            while let Some(name) = pending.pop() {
                if let Some(callers) = self.dependents.get(name) {
                    pending.extend(callers.iter().filter(|caller| seen.insert(caller)));
                }
            }
            let direct = self.dependents.get(package).map_or(0, BTreeSet::len);
            counts.insert(package.as_str(), (seen.len() - 1, direct));
        }
        counts
    }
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
            if file == "contract-gen" || path.starts_with("tools/contract-gen") {
                checks.contracts = true;
                checks.packages.insert("contract-gen".into());
                continue;
            }
            if path.starts_with("contracts") {
                checks.contracts = true;
                if dependents {
                    checks.packages.insert("dtnext-contract".into());
                }
                continue;
            }
            if file == "crates/dtnext-contract/src/generated.rs" {
                checks.contracts = true;
            }
            if !explicit
                && matches!(file.as_str(), "Cargo.toml" | "Cargo.lock")
                && path.is_file()
                && let Some(packages) = workspace_packages(&mut workspace)?.local_changes(&file)?
            {
                checks.contracts |= packages.contains("contract-gen");
                checks.packages.extend(packages);
                continue;
            }
            if matches!(
                file.as_str(),
                "Cargo.toml" | "Cargo.lock" | ".cargo/config.toml" | "workspace"
            ) {
                checks.workspace = true;
                continue;
            }
            if file == GUI || path.starts_with("tools/gpui") {
                checks.packages.insert(GUI.into());
                continue;
            }
            if file == XTASK || path.starts_with("tools/xtask") {
                if path.starts_with("tools/xtask/src/shared") || file == "tools/xtask/catalog.json"
                {
                    checks.packages.insert(GUI.into());
                }
                checks.packages.insert(XTASK.into());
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
            }
            workspace.include_tools()?;
            for package in &checks.packages {
                if let Some(callers) = workspace.dependents.get(package) {
                    checks
                        .dependents
                        .extend(callers.difference(&checks.packages).cloned());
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
            if offline {
                cmd.arg("--offline");
            }
            if let Some(path) = manifest {
                cmd.arg("--manifest-path").arg(path);
            }
            Ok(cmd)
        };
        let mut selected: BTreeSet<_> = self
            .packages
            .union(&self.dependents)
            .map(String::as_str)
            .collect();
        let gui = selected.remove(GUI);
        let xtask = selected.remove(XTASK);
        if self.contracts {
            selected.remove("contract-gen");
        }
        if self.workspace || !selected.is_empty() {
            let mut cmd = check(None)?;
            if self.workspace {
                cmd.arg("--workspace");
            } else {
                for package in selected {
                    cmd.arg("-p").arg(package);
                }
            }
            execute(&mut cmd, plan)?;
        }
        if xtask {
            execute(&mut check(Some(XTASK_MANIFEST))?, plan)?;
        }
        for manifest in &self.manifests {
            execute(&mut check(Some(manifest))?, plan)?;
        }
        if gui {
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
    /// 共享接口变化时追加一层直接依赖方，含独立的 xtask 和 GPUI 工作区
    #[arg(long)]
    dependents: bool,
    /// 包名、工具 ID、源码路径或 workspace。缺省按 HEAD 及未跟踪文件选择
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
