use crate::{cargo, contract, execute, gui, qa, tool};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn changed_files() -> Result<Vec<String>> {
    let repo = env::current_dir()?.to_string_lossy().replace('\\', "/");
    let mut files = Vec::new();
    // 重命名按删除和新增处理，跨包移动时两端都要检查。
    for args in [
        &["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ] {
        let output = Command::new("git")
            .args([
                "-c",
                &format!("safe.directory={repo}"),
                "-c",
                "core.safecrlf=false",
            ])
            .args(args)
            .output()
            .context("无法运行 Git，请显式指定检查目标。")?;
        ensure!(
            output.status.success(),
            "无法读取 Git 改动，请显式指定检查目标。\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        files.extend(
            String::from_utf8(output.stdout)?
                .split_terminator('\0')
                .map(str::to_owned),
        );
    }
    Ok(files)
}

fn workspace_packages() -> Result<HashMap<PathBuf, String>> {
    let output = cargo()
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
    let mut members = HashMap::new();
    for package in metadata["packages"]
        .as_array()
        .context("缺少工作区包列表")?
    {
        let name = package["name"].as_str().context("缺少 Cargo 包名")?;
        let manifest = package["manifest_path"]
            .as_str()
            .context("缺少 Cargo 清单路径")?;
        let relative = Path::new(manifest).strip_prefix(root)?;
        members.insert(relative.to_owned(), name.to_owned());
    }
    Ok(members)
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
    qa: bool,
    packages: BTreeSet<String>,
    manifests: BTreeSet<String>,
    scripts: BTreeSet<String>,
}

impl Checks {
    fn select(files: Vec<String>, explicit: bool) -> Result<Self> {
        let mut checks = Checks::default();
        let mut members = HashMap::new();
        for mut file in files {
            if explicit {
                file = target_path(&file)?;
            }
            let path = Path::new(&file);
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(ext, "md" | "txt" | "rst") {
                continue;
            }
            if matches!(
                file.as_str(),
                "qa" | qa::CATALOG
                    | "scripts/audit/ClientQaCoverage.psm1"
                    | "docs/audit/client-route-index.csv"
            ) {
                checks.qa = true;
                if ext != "psm1" {
                    continue;
                }
            }
            if path.starts_with("scripts/audit") || path.starts_with("scripts/release") {
                if matches!(ext, "ps1" | "psm1" | "psd1") && path.is_file() {
                    checks.scripts.insert(file);
                }
                continue;
            }
            if file == "contract-gen"
                || path.starts_with("contracts")
                || path.starts_with("tools/contract-gen")
            {
                checks.contracts = true;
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
                checks.manifests.insert("tools/xtask/Cargo.toml".into());
                continue;
            }
            if !explicit && !path.starts_with("tools") && !path.starts_with("crates") {
                continue;
            }
            if members.is_empty() {
                members = workspace_packages()?;
            }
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
        Ok(checks)
    }

    fn scripts(&self, plan: bool) -> Result<()> {
        for script in &self.scripts {
            println!("> PowerShell 语法检查 {script}");
        }
        if self.qa {
            println!("> 校验客户端验收目录");
        }
        if plan || (self.scripts.is_empty() && !self.qa) {
            return Ok(());
        }
        let status = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-Command", r#"
                $ErrorActionPreference = 'Stop'
                foreach ($file in ($env:XTASK_PS_FILES | ConvertFrom-Json)) {
                    $errors = $null
                    $path = (Resolve-Path -LiteralPath $file).Path
                    $null = [Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$errors)
                    if ($errors) { throw ($errors -join [Environment]::NewLine) }
                }
                if ($env:XTASK_CHECK_QA -eq 'true') {
                    Import-Module ./scripts/audit/ClientQaCoverage.psm1
                    $null = Get-ClientQaPlan
                }
            "#])
            .env("XTASK_PS_FILES", serde_json::to_string(&self.scripts)?)
            .env("XTASK_CHECK_QA", self.qa.to_string())
            .status()
            .context("审计和发布脚本检查需要 pwsh，完整验收目录校验需要 PowerShell 7.2+。")?;
        ensure!(status.success(), "专项检查失败。");
        Ok(())
    }

    fn run(&self, offline: bool, plan: bool) -> Result<()> {
        if self == &Self::default() {
            println!("没有匹配的检查项。");
            return Ok(());
        }
        self.scripts(plan)?;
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
        let check = || {
            let mut cmd = cargo();
            cmd.arg("check");
            if offline {
                cmd.arg("--offline");
            }
            cmd
        };
        if self.workspace || !self.packages.is_empty() {
            let mut cmd = check();
            if self.workspace {
                cmd.arg("--workspace");
            } else {
                for package in &self.packages {
                    cmd.arg("-p").arg(package);
                }
            }
            execute(&mut cmd, plan)?;
        }
        for manifest in &self.manifests {
            let mut cmd = if manifest == "tools/xtask/Cargo.toml" {
                let mut cmd = crate::host_cargo();
                cmd.args(["check", "--locked"]);
                if offline {
                    cmd.arg("--offline");
                }
                cmd
            } else {
                check()
            };
            execute(cmd.arg("--manifest-path").arg(manifest), plan)?;
        }
        if self.gui {
            gui::check(offline, plan)?;
        }
        Ok(())
    }
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let mut targets = Vec::new();
    let (mut offline, mut plan) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--offline" => offline = true,
            "--plan" => plan = true,
            _ => targets.push(arg.clone()),
        }
    }
    let explicit = !targets.is_empty();
    if !explicit {
        targets = changed_files()?;
    }
    Checks::select(targets, explicit)?.run(offline, plan)
}
