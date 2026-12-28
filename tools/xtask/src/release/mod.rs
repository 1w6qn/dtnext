mod archive;
mod build;
mod desktop;
mod platform;

use crate::{git, tool_catalog::DesktopBundle};
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use platform::Platform;
use regex::Regex;
use std::{
    env,
    path::{Path, PathBuf},
};

const PUBLIC_RELEASES: &[(&str, &str)] = &[
    (DesktopBundle::Full.platform(), "Windows 桌面版"),
    (DesktopBundle::Management.platform(), "Windows 本机管理包"),
    (Platform::Core.id(), "Windows CLI"),
    (Platform::Linux.id(), "Linux CLI"),
];

#[derive(Parser)]
#[command(bin_name = "cargo xtask release", no_binary_name = true)]
struct Release {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 按目标平台构建并打包。--check 只检查选定的组件
    Build(BuildOptions),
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
    /// 核对组装部件与公开发行包，并生成公开 SHA256SUMS.txt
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

#[derive(clap::Args)]
struct BuildOptions {
    #[arg(long, value_enum)]
    platform: Platform,
    /// 完整版本及宿主三元组，例如 1.99.1-x86_64-pc-windows-gnu
    #[arg(long)]
    toolchain: String,
    #[arg(long)]
    check: bool,
    #[arg(long)]
    use_installed: bool,
    #[arg(long)]
    offline: bool,
}

struct Provenance {
    label: String,
    commit: String,
    dirty: bool,
}

fn matches_release(data: &serde_json::Value, label: &str, commit: &str) -> bool {
    data["schema"] == 1
        && data["release"] == label
        && data["commit"] == commit
        && data["dirty"] == false
}

fn validate_tag(tag: &str) -> Result<()> {
    ensure!(
        Regex::new(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")?.is_match(tag),
        "仅支持稳定版本标签 vMAJOR.MINOR.PATCH"
    );
    Ok(())
}

fn validate_commit(commit: &str) -> Result<()> {
    ensure!(
        Regex::new("^[0-9a-f]{40}$")?.is_match(commit),
        "无效的 Git 提交哈希"
    );
    Ok(())
}

fn provenance() -> Result<Provenance> {
    let commit = crate::git_head()?;
    validate_commit(&commit)?;
    let label = if env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && env::var("GITHUB_REF_TYPE").as_deref() == Ok("tag")
    {
        let tag = env::var("GITHUB_REF_NAME")?;
        validate_tag(&tag)?;
        tag
    } else {
        format!("git-{}", &commit[..12])
    };
    let dirty = !git(&["status", "--porcelain=v1", "--untracked-files=all"])?.is_empty();
    Ok(Provenance {
        label,
        commit,
        dirty,
    })
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    match Release::parse_from(args).command {
        Action::Build(options) => build::build(options),
        Action::Desktop {
            directory,
            management_only,
            from_core,
        } => {
            let bundle = if management_only {
                DesktopBundle::Management
            } else {
                DesktopBundle::Full
            };
            let base = if management_only && !from_core {
                Platform::Service
            } else {
                Platform::Core
            };
            desktop::assemble(&directory, bundle, base)
        }
        Action::Management {
            rust_version,
            offline,
        } => {
            ensure!(cfg!(windows), "本机管理包需要 Windows x64");
            ensure!(!provenance()?.dirty, "请从已提交的干净工作区构建管理包");
            let msvc = crate::gui::toolchain();
            ensure!(
                msvc.join("cargo.exe").is_file() && msvc.join("rustc.exe").is_file(),
                "缺少 MSVC 工具链，请将 DTNEXT_GPUI_TOOLCHAIN 指向 bin 目录"
            );
            for platform in [Platform::Service, Platform::Gpui] {
                build::build(BuildOptions {
                    platform,
                    toolchain: format!("{rust_version}-{}", platform.target()),
                    check: false,
                    use_installed: true,
                    offline,
                })?;
            }
            desktop::assemble(
                Path::new("target/release-out"),
                DesktopBundle::Management,
                Platform::Service,
            )
        }
        Action::VerifyAssets {
            directory,
            tag,
            commit,
        } => {
            validate_tag(&tag)?;
            validate_commit(&commit)?;
            archive::verify(&directory, &tag, &commit)
        }
        Action::Notes { repository, tag } => {
            ensure!(
                Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")?.is_match(&repository),
                "无效的 GitHub 仓库名"
            );
            validate_tag(&tag)?;
            let base = format!("https://github.com/{repository}/releases/download/{tag}");
            for &(platform, title) in PUBLIC_RELEASES {
                let file = archive::package_name(platform, &tag);
                println!("- [{title}]({base}/{file})");
            }
            println!(
                "- [SHA-256]({base}/{})",
                crate::tool_catalog::RELEASE_CHECKSUMS
            );
            Ok(())
        }
    }
}
