//! 只读本机安装的 AVG 文本，不启动客户端。

mod catalogue;
mod inventory;
mod listing;
mod read;
mod rift_orders;
mod text;

use anyhow::Result;
use clap::Subcommand;
use std::{io::Write, path::PathBuf};
use text::valid_id;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// 列出本机已安装资源里的剧情；没有回顾记录时分类为空。
    List {
        #[arg(long)]
        game_dir: PathBuf,
        /// 匹配安装原包时才读取剧情标题和分类。
        #[arg(long, value_name = "DIR")]
        package: Option<PathBuf>,
        /// 按剧情 ID、章节名、标题或关卡编号筛选。
        #[arg(long)]
        search: Option<String>,
    },
    /// 阅读单条剧情；默认输出整理后的对白与旁白。
    Read {
        #[arg(long)]
        game_dir: PathBuf,
        /// 匹配安装原包时才读取剧情标题和分类。
        #[arg(long, value_name = "DIR", conflicts_with_all = ["plain", "rift_revisits"])]
        package: Option<PathBuf>,
        #[arg(long)]
        id: String,
        /// list 返回的可选资源包定位信息。
        #[arg(long)]
        bundle: Option<String>,
        /// 目录返回的脚本摘要；用于同名脚本或检测刷新后的内容变化。
        #[arg(long)]
        sha256: Option<String>,
        /// 复用已扫描的目录；和 --bundle 同用时，不跨包读取标题或分类。
        #[arg(long, requires = "sha256")]
        source_id: Option<String>,
        /// 不整理对白，保留原始 AVG 脚本。
        #[arg(long)]
        raw: bool,
        /// 只输出文本，便于重定向到用户选择的位置。
        #[arg(long)]
        plain: bool,
        /// 从固有陌域 AVG 提取完整选项路径的规则 JSON，不输出本地化文本。
        #[arg(long, conflicts_with_all = ["raw", "plain"])]
        rift_revisits: bool,
    },
}

fn print_json(value: &serde_json::Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    Ok(())
}

pub(crate) fn run(command: Command) -> Result<()> {
    match command {
        Command::List {
            game_dir,
            package,
            search,
        } => listing::list(&game_dir, package.as_deref(), search),
        Command::Read {
            game_dir,
            package,
            id,
            bundle,
            sha256: expected,
            source_id,
            raw,
            plain,
            rift_revisits,
        } => read::Request {
            id,
            bundle,
            expected,
            source_id,
            package,
            raw,
            plain,
            rift_revisits,
        }
        .run(&game_dir),
    }
}
