use anyhow::Result;
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Loader,
    Capture,
}

/// 根据本仓库的安装记录恢复客户端原文件。默认仅检查，保留备份与配置。
#[derive(Parser)]
#[command(bin_name = "cargo xtask client-restore", no_binary_name = true)]
struct Options {
    component: Kind,
    /// 必须与安装记录一致的本机绝对路径
    #[arg(long)]
    game_dir: PathBuf,
    /// 正常退出游戏和启动器后，确认执行恢复
    #[arg(long)]
    apply: bool,
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = Options::parse_from(args);
    #[cfg(windows)]
    {
        use dtnext_client_bridge::restore::{ComponentKind, restore};
        let component = match options.component {
            Kind::Loader => ComponentKind::Loader,
            Kind::Capture => ComponentKind::Capture,
        };
        restore(
            &std::env::current_dir()?,
            component,
            &options.game_dir,
            options.apply,
            |line| println!("{line}"),
        )
    }
    #[cfg(not(windows))]
    {
        let _ = options;
        anyhow::bail!("客户端文件恢复仅适用于 Windows")
    }
}
