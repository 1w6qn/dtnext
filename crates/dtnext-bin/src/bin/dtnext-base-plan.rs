//! 从已有 JSON 存档只读规划固定布局的龙门币和经验产出。
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use dtnext_data::Package;
use dtnext_shard::base_plan::{self, Options};
use dtnext_state::PlayerState;

#[derive(Parser)]
#[command(about = "固定布局的基建产出与排班求解，不写回存档")]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    package: PathBuf,
    #[arg(long)]
    start_ts: Option<i64>,
    /// JSON 规划配置（可省略字段）；显式传入的旧 CLI 参数覆盖配置。
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long)]
    hours: Option<i64>,
    #[arg(long)]
    shift_hours: Option<i64>,
    #[arg(long)]
    beam: Option<usize>,
    #[arg(long)]
    branches: Option<usize>,
    /// 班初组合搜索的轮数；大于 0 时可在同一班次组合多间房的调整。
    #[arg(long)]
    refine_rounds: Option<usize>,
    /// 赤金安全库存；未传时保留全部期初赤金，传 0 则期初库存全可用于交单。
    #[arg(long)]
    gold_reserve: Option<i64>,
    /// 规划区间内累计可用的无人机上限。默认不加速。
    #[arg(long)]
    max_drones: Option<i64>,
    /// 同一次收货时比较的加速分支数；传 1 回退到逐单贪心。
    #[arg(long)]
    boost_beam: Option<usize>,
    /// 从无人机空槽起算，每次上线尽量用完实际自然恢复的无人机。
    #[arg(long)]
    drain_natural_drones: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let mut options = if let Some(path) = &args.config {
        let bytes = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_slice::<Options>(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .with_context(|| format!("parse {}", path.display()))?
    } else {
        Options::default()
    };
    options.start = args.start_ts.or(options.start);
    options.hours = args.hours.unwrap_or(options.hours);
    options.shift_hours = args.shift_hours.unwrap_or(options.shift_hours);
    if args.shift_hours.is_some() {
        options.shift_pattern.clear();
        options.visit_schedule = None;
    }
    options.beam = args.beam.unwrap_or(options.beam);
    options.branches = args.branches.unwrap_or(options.branches);
    options.refine_rounds = args.refine_rounds.unwrap_or(options.refine_rounds);
    options.gold_reserve = args.gold_reserve.or(options.gold_reserve);
    options.max_drones = args.max_drones.unwrap_or(options.max_drones);
    options.boost_beam = args.boost_beam.unwrap_or(options.boost_beam);
    options.drain_natural_drones |= args.drain_natural_drones;
    let bytes =
        std::fs::read(&args.save).with_context(|| format!("read {}", args.save.display()))?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let json: serde_json::Value = serde_json::from_slice(bytes).context("parse save snapshot")?;
    let user = json
        .get("user")
        .filter(|value| value.is_object())
        .unwrap_or(&json);
    let state =
        PlayerState::from_save_json(&serde_json::to_vec(user)?).context("load player state")?;
    let package =
        Package::open(&args.package).with_context(|| format!("open {}", args.package.display()))?;
    let report = base_plan::solve(&state, &package, options)?;
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    Ok(())
}
