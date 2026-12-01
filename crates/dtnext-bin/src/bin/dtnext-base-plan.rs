//! 从已有 JSON 存档只读规划固定布局的龙门币产出。
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use dtnext_data::Package;
use dtnext_shard::base_plan::{self, Options};
use dtnext_state::PlayerState;

#[derive(Parser)]
#[command(about = "固定布局的龙门币排班求解，不写回存档")]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    package: PathBuf,
    #[arg(long)]
    start_ts: Option<i64>,
    #[arg(long, default_value_t = 48)]
    hours: i64,
    #[arg(long, default_value_t = 8)]
    shift_hours: i64,
    #[arg(long, default_value_t = 4)]
    beam: usize,
    #[arg(long, default_value_t = 24)]
    branches: usize,
    /// 班初组合搜索的轮数；大于 0 时可在同一班次组合多间房的调整。
    #[arg(long, default_value_t = 0)]
    refine_rounds: usize,
    /// 赤金安全库存；未传时保留全部期初赤金，传 0 则期初库存全可用于交单。
    #[arg(long)]
    gold_reserve: Option<i64>,
    /// 规划区间内累计可用的无人机上限。默认不加速。
    #[arg(long, default_value_t = 0)]
    max_drones: i64,
    /// 同一次收货时比较的加速分支数；传 1 回退到逐单贪心。
    #[arg(long, default_value_t = 3)]
    boost_beam: usize,
    /// 从无人机空槽起算，每次上线尽量用完实际自然恢复的无人机。
    #[arg(long)]
    drain_natural_drones: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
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
    let report = base_plan::solve(
        &state,
        &package,
        Options {
            start: args.start_ts,
            hours: args.hours,
            shift_hours: args.shift_hours,
            beam: args.beam,
            branches: args.branches,
            refine_rounds: args.refine_rounds,
            gold_reserve: args.gold_reserve,
            max_drones: args.max_drones,
            boost_beam: args.boost_beam,
            drain_natural_drones: args.drain_natural_drones,
        },
    )?;
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    Ok(())
}
