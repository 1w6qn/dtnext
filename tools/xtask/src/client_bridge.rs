use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use std::{env, path::PathBuf};

use dtnext_client_bridge as bridge_install;

/// 构建、安装或更新 PC 客户端桥。
#[derive(Parser)]
#[command(bin_name = "cargo xtask client-bridge", no_binary_name = true)]
struct Options {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 构建客户端桥 DLL、CLI 和代理加载器
    Build {
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        plan: bool,
    },
    /// 把代理加载器和客户端桥 DLL 安装到已退出的客户端目录
    Install {
        /// 已识别的国服 PC 客户端目录
        #[arg(long)]
        game_dir: PathBuf,
        /// 默认 target/debug/il2cpp_bridge.dll
        #[arg(long)]
        bridge_dll: Option<PathBuf>,
        /// 默认 tools/il2cpp/bridge/loader/dist/d3dcompiler_47.dll
        #[arg(long)]
        proxy_dll: Option<PathBuf>,
        /// 默认 tools/il2cpp/bridge/loader/install.state.json
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// 只更新已登记安装中的客户端桥 DLL
    Update {
        #[arg(long)]
        game_dir: PathBuf,
        #[arg(long)]
        bridge_dll: Option<PathBuf>,
        #[arg(long)]
        state: Option<PathBuf>,
    },
}

fn build_bridge(repo: &std::path::Path, offline: bool, plan: bool) -> Result<()> {
    let mut cmd = crate::cargo()?;
    cmd.arg("build");
    crate::tool_catalog::desktop_targets(&mut cmd, "client-bridge")?;
    if offline {
        cmd.arg("--offline");
    }
    crate::artifacts::build(&mut cmd, plan)?;
    if plan {
        let mut proxy = bridge_install::proxy_build_command(repo)?;
        crate::execute(&mut proxy, true)?;
        return Ok(());
    }
    let proxy = bridge_install::build_proxy(repo)?;
    println!("代理加载器：{}", proxy.display());
    println!("客户端桥与代理加载器已构建。");
    Ok(())
}

fn print_outcome(action: &str, outcome: &bridge_install::Outcome) {
    let label = if outcome.changed {
        if action == "install" {
            "已安装客户端桥"
        } else {
            "已更新客户端桥"
        }
    } else {
        "客户端桥已是最新"
    };
    println!("{label}：{}", outcome.game_dir);
    println!("  代理 SHA-256    {}", outcome.proxy_sha256);
    println!("  原文件 SHA-256  {}", outcome.original_sha256);
    println!("  桥 DLL SHA-256  {}", outcome.bridge_sha256);
    if let Some(backup) = &outcome.backup {
        println!("  旧桥备份        {backup}");
    }
    println!("  安装记录        {}", outcome.state_path);
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = Options::parse_from(args);
    let repo = env::current_dir()?;
    match options.command {
        Action::Build { offline, plan } => build_bridge(&repo, offline, plan),
        Action::Install {
            game_dir,
            bridge_dll,
            proxy_dll,
            state,
        } => {
            let bridge_dll =
                bridge_dll.unwrap_or_else(|| bridge_install::default_bridge_path(&repo));
            let proxy_dll =
                proxy_dll.unwrap_or_else(|| bridge_install::default_proxy_path(&repo));
            let state = state.unwrap_or_else(|| bridge_install::default_state_path(&repo));
            ensure!(
                bridge_dll.is_file(),
                "找不到客户端桥 DLL：{}（先运行 cargo xtask client-bridge build）",
                bridge_dll.display()
            );
            ensure!(
                proxy_dll.is_file(),
                "找不到代理加载器 DLL：{}（先运行 cargo xtask client-bridge build）",
                proxy_dll.display()
            );
            let outcome = bridge_install::install(&game_dir, &bridge_dll, &proxy_dll, &state)
                .with_context(|| format!("安装客户端桥失败：{}", game_dir.display()))?;
            print_outcome("install", &outcome);
            Ok(())
        }
        Action::Update {
            game_dir,
            bridge_dll,
            state,
        } => {
            let bridge_dll =
                bridge_dll.unwrap_or_else(|| bridge_install::default_bridge_path(&repo));
            let state = state.unwrap_or_else(|| bridge_install::default_state_path(&repo));
            ensure!(
                bridge_dll.is_file(),
                "找不到客户端桥 DLL：{}（先运行 cargo xtask client-bridge build）",
                bridge_dll.display()
            );
            let outcome = bridge_install::update(&game_dir, &bridge_dll, &state)
                .with_context(|| format!("更新客户端桥失败：{}", game_dir.display()))?;
            print_outcome("update", &outcome);
            Ok(())
        }
    }
}

