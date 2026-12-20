mod archive;
mod build;
mod desktop;
mod licenses;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use regex::Regex;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Parser)]
#[command(bin_name = "cargo xtask release", no_binary_name = true)]
struct Release {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 按目标平台构建并打包。--check 只检查选定的组件
    Build {
        #[arg(long, value_parser = ["windows-x64-core","windows-x64-service","windows-x64-gpui","linux-x64"])]
        platform: String,
        /// 完整版本及宿主三元组，例如 1.99.1-x86_64-pc-windows-gnu
        #[arg(long)]
        toolchain: String,
        #[arg(long)]
        check: bool,
        #[arg(long)]
        use_installed: bool,
        #[arg(long)]
        offline: bool,
    },
    /// 从已校验的 Windows 组件包组装独立桌面包
    Desktop {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        management_only: bool,
        /// 使用 Core 包内的服务组件组装管理版
        #[arg(long, requires = "management_only")]
        from_core: bool,
    },
    /// 使用本机 GNU 和 MSVC 工具链构建管理版
    Management {
        #[arg(long)]
        rust_version: String,
        #[arg(long)]
        offline: bool,
    },
    /// 核对五个发行包并生成 SHA256SUMS.txt
    VerifyAssets {
        #[arg(long)]
        directory: PathBuf,
        #[arg(long)]
        tag: String,
        #[arg(long)]
        commit: String,
    },
    /// 输出发行页的下载指引
    Notes {
        #[arg(long)]
        repository: String,
        #[arg(long)]
        tag: String,
    },
}

struct Component {
    id: String,
    package: String,
    path: String,
    check_help: bool,
}

fn components(platform: &str, desktop_only: bool) -> Result<Vec<Component>> {
    let mut components = Vec::new();
    for tool in crate::tools() {
        if (platform == "windows-x64-service" && !tool.service)
            || (desktop_only && !tool.desktop)
            || (platform == "windows-x64-gpui") != (tool.id == "gui")
        {
            continue;
        }
        let path = if platform == "linux-x64" {
            let Some(path) = tool.unix else { continue };
            path
        } else {
            tool.windows.to_str().context("无效的 Windows 组件路径")?
        };
        ensure!(
            Path::new(path)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
                && !path.contains('\\'),
            "无效的归档路径 {path}"
        );
        components.push(Component {
            id: tool.id.into(),
            package: tool.package.into(),
            path: path.into(),
            check_help: tool.check_help,
        });
    }
    if platform == "windows-x64-gpui" {
        // 原生启动器只随发行包构建，不注册为开发工具。
        components.push(Component {
            id: "launcher".into(),
            package: crate::tool_catalog::required("gui").package.into(),
            path: crate::tool_catalog::LAUNCHER.into(),
            check_help: false,
        });
    }
    ensure!(!components.is_empty(), "没有匹配 {platform} 的发布组件");
    Ok(components)
}

fn git(args: &[&str]) -> Result<Vec<u8>> {
    let root = env::current_dir()?.to_string_lossy().replace('\\', "/");
    let output = Command::new("git")
        .args([
            "-c",
            &format!("safe.directory={root}"),
            "-c",
            "core.safecrlf=false",
        ])
        .args(args)
        .output()
        .context("无法启动 Git")?;
    ensure!(
        output.status.success(),
        "Git {} 失败，{}",
        args[0],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

fn validate_tag(tag: &str) -> Result<()> {
    ensure!(
        Regex::new(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")?.is_match(tag),
        "仅支持稳定版本标签 vMAJOR.MINOR.PATCH"
    );
    Ok(())
}

fn validate(tag: &str, commit: &str) -> Result<()> {
    validate_tag(tag)?;
    ensure!(
        Regex::new("^[0-9a-f]{40}$")?.is_match(commit),
        "无效的 Git 提交哈希"
    );
    Ok(())
}

fn provenance() -> Result<(String, String, bool)> {
    let commit = String::from_utf8(git(&["rev-parse", "--verify", "HEAD"])?)?
        .trim()
        .to_owned();
    ensure!(
        Regex::new("^[0-9a-f]{40}$")?.is_match(&commit),
        "无效的 Git 提交哈希"
    );
    let label = if env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag")
    {
        let tag = env::var("GITHUB_REF_NAME")?;
        validate(&tag, &commit)?;
        tag
    } else {
        format!("git-{}", &commit[..12])
    };
    let dirty = !git(&["status", "--porcelain=v1", "--untracked-files=all"])?.is_empty();
    Ok((label, commit, dirty))
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    match Release::parse_from(args).command {
        Action::Build {
            platform,
            toolchain,
            check,
            use_installed,
            offline,
        } => build::build(&platform, &toolchain, check, use_installed, offline),
        Action::Desktop {
            directory,
            management_only,
            from_core,
        } => desktop::assemble(&directory, management_only, from_core),
        Action::Management {
            rust_version,
            offline,
        } => {
            ensure!(cfg!(windows), "本机管理包需要 Windows x64");
            ensure!(!provenance()?.2, "请从已提交的干净工作区构建管理包");
            let msvc = crate::gui::toolchain();
            ensure!(
                msvc.join("cargo.exe").is_file() && msvc.join("rustc.exe").is_file(),
                "缺少 MSVC 工具链，请将 DTNEXT_GPUI_TOOLCHAIN 指向 bin 目录"
            );
            for (platform, abi) in [("windows-x64-service", "gnu"), ("windows-x64-gpui", "msvc")] {
                build::build(
                    platform,
                    &format!("{rust_version}-x86_64-pc-windows-{abi}"),
                    false,
                    true,
                    offline,
                )?;
            }
            desktop::assemble(Path::new("target/release-out"), true, false)
        }
        Action::VerifyAssets {
            directory,
            tag,
            commit,
        } => {
            validate(&tag, &commit)?;
            archive::verify(&directory, &tag, &commit)
        }
        Action::Notes { repository, tag } => {
            ensure!(
                Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")?.is_match(&repository),
                "无效的 GitHub 仓库名"
            );
            validate_tag(&tag)?;
            let base = format!("https://github.com/{repository}/releases/download/{tag}");
            for (title, file) in [
                ("Windows 桌面版", "windows-x64-desktop.zip"),
                ("Windows 本机管理版", "windows-x64-management.zip"),
                ("Windows CLI", "windows-x64-core.zip"),
                ("Linux CLI", "linux-x64.tar.gz"),
                ("Windows 桌面开发组件", "windows-x64-gpui.zip"),
            ] {
                println!("- [{title}]({base}/dtnext-{tag}-{file})");
            }
            println!("- [SHA-256]({base}/SHA256SUMS.txt)");
            Ok(())
        }
    }
}
