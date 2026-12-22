use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::planner::{proof, Options};
use anyhow::{ensure, Context, Result};
use clap::Parser;
use dtnext_data::Package;
use dtnext_state::PlayerState;

include!("cli_reports.rs");
mod planner;
mod proof_cover;

#[derive(Parser)]
#[command(about = "固定布局的基建产出与排班求解，不写回存档")]
struct Args {
    #[arg(
        long,
        required_unless_present_any = ["snapshot_db", "list_presets", "show_config", "sample_all_operators"],
        conflicts_with = "snapshot_db"
    )]
    save: Option<PathBuf>,
    /// Read committed player data directly from a stopped local server's redb snapshot.
    #[arg(long)]
    snapshot_db: Option<PathBuf>,
    #[arg(long, required_unless_present_any = ["list_presets", "show_config"])]
    package: Option<PathBuf>,
    /// 从指定内容包生成全干员合成存档（标准输出，不读取真实存档）。
    #[arg(long, requires = "package", conflicts_with_all = [
        "save", "snapshot_db", "list_presets", "show_config", "prove_optimal", "compare",
        "verify_optimal_proof", "check_quality", "check_tree", "check_seat"
    ])]
    sample_all_operators: bool,
    /// 只在合成样本中限制最高精英阶段，能力不足的干员仍使用自己的最高合法阶段。
    #[arg(long, requires = "sample_all_operators", value_parser = clap::value_parser!(u8).range(0..=2))]
    sample_phase_cap: Option<u8>,
    #[arg(long)]
    start_ts: Option<i64>,
    /// JSON 规划配置（可省略字段）；显式传入的旧 CLI 参数覆盖配置。
    #[arg(long)]
    config: Option<PathBuf>,
    /// 在只读副本上重放用户确认的历史，仅规划余下的上线时段。
    #[arg(long, requires = "config", conflicts_with_all = [
        "prove_optimal", "verify_optimal_proof", "check_quality", "check_tree", "check_seat",
        "compare", "show_config", "list_presets", "sample_all_operators"
    ])]
    resume_day: Option<PathBuf>,
    /// 从常用玩法加载起点；配置文件和显式参数仍可覆盖。
    #[arg(long)]
    preset: Option<String>,
    /// 列出预设的稳定 ID、用途和参数，不读取存档。
    #[arg(long, conflicts_with_all = ["show_config", "prove_optimal", "compare"])]
    list_presets: bool,
    /// 打印合并后的生效配置，不读存档或内容包。
    #[arg(long, conflicts_with_all = ["prove_optimal", "compare", "check_quality", "check_tree", "check_seat"])]
    show_config: bool,
    /// 与 --config 对比的另一份 JSON 配置；可重复传入。
    #[arg(long, requires = "config")]
    compare: Vec<PathBuf>,
    /// 同时输出每个成功方案的完整班表。
    #[arg(long, requires = "compare")]
    compare_details: bool,
    /// 对小规模规划另行穷举排班和配方，报告目标差距。
    #[arg(long, conflicts_with = "compare")]
    check_quality: bool,
    /// 不剪掉跨班分支，检查给定候选生成策略下的最优值。
    #[arg(long, conflicts_with_all = ["compare", "check_quality"])]
    check_tree: bool,
    /// 末班指定座位遍历全员替换与交换，如 slot_24:1（从 1 计数）。
    #[arg(long, conflicts_with_all = ["compare", "check_quality", "check_tree"])]
    check_seat: Option<String>,
    /// 遍历全部联合排班，不按束宽或技能截断。仅完整覆盖后确认最优。
    #[arg(long, conflicts_with_all = ["compare", "check_quality", "check_tree", "check_seat"])]
    prove_optimal: bool,
    /// 证明遍历的班次转移上限，默认 20000，0 表示不限；不含导入重放和独立的换座试跑。
    #[arg(long)]
    proof_budget: Option<usize>,
    /// 证明计算的软时限（毫秒）；载入资源和最终重放不计入。
    #[arg(long, value_parser = clap::value_parser!(u64).range(10..=600_000))]
    proof_time_ms: Option<u64>,
    /// 不使用收益松弛、状态合并或排班引导，直接穷举同一决策空间。
    #[arg(long)]
    proof_unpruned: bool,
    /// 核对已完成证明的报告与原存档、内容包和班表，再搜索反例。
    #[arg(long, conflicts_with_all = [
        "prove_optimal", "compare", "check_quality", "check_tree", "check_seat",
        "config", "preset", "list_presets", "show_config", "start_ts", "hours", "shift_hours", "beam", "branches", "refine_rounds",
        "gold_reserve", "max_drones", "boost_beam", "drain_natural_drones"
    ])]
    verify_optimal_proof: Option<PathBuf>,
    /// 从上次报告重放可行班表作为搜索起点，不采信报告的最优标记或上界。
    #[arg(
        long,
        requires = "prove_optimal",
        conflicts_with = "verify_optimal_proof"
    )]
    proof_witness: Option<PathBuf>,
    /// Independently rule out a better schedule within this exact root prefix.
    #[arg(long, value_delimiter = ',', requires = "prove_optimal",
        conflicts_with_all = ["resume_exploration", "proof_exploration_journal", "proof_policy_candidate"])]
    proof_root_cell: Vec<usize>,
    /// Restrict the digit after --proof-root-cell (or the first digit) to LO:HI, with HI exclusive.
    #[arg(long, value_parser = parse_root_range, requires = "prove_optimal",
        conflicts_with_all = ["proof_root_cover", "resume_exploration", "proof_exploration_journal", "proof_policy_candidate"])]
    proof_root_range: Option<[usize; 2]>,
    /// Recompute every listed cell and verify that their prefixes cover the entire root.
    #[arg(long, requires = "prove_optimal",
        conflicts_with_all = ["proof_root_cell", "proof_root_range", "resume_exploration", "proof_exploration_journal", "proof_policy_candidate"])]
    proof_root_cover: Option<PathBuf>,
    /// Independently evaluate a worklist; do not require or certify global coverage.
    #[arg(long, requires = "prove_optimal", conflicts_with_all = ["proof_root_cell", "proof_root_range", "proof_root_cover", "resume_exploration", "proof_exploration_journal", "proof_policy_candidate"])]
    proof_root_cells: Option<PathBuf>,
    /// Use trade-first staffing order with a cursorVersion:5 cell manifest.
    #[arg(long, requires = "prove_optimal")]
    proof_trade_first: bool,
    /// 接着探索见证报告中的待查分支；不把导入的进度视为独立证明。
    #[arg(long, requires = "proof_witness")]
    resume_exploration: bool,
    /// 追加保存或读取待查前沿；即使尚无可行班表也可续查，不提供证明。
    #[arg(
        long,
        requires = "prove_optimal",
        conflicts_with = "resume_exploration"
    )]
    proof_exploration_journal: Option<PathBuf>,
    /// 仅试跑另一份报告里的决策，按当前配置重新算收益，不继承其分数或证明。
    #[arg(
        long,
        requires = "prove_optimal",
        conflicts_with = "verify_optimal_proof"
    )]
    proof_policy_candidate: Option<PathBuf>,
    /// 重放见证后试换末班（槽位:座号）或双班的首班（1/槽位:座号），只改善可行下界。
    #[arg(long, requires = "prove_optimal", conflicts_with_all = ["proof_unpruned", "verify_optimal_proof", "resume_exploration", "proof_exploration_journal", "proof_root_cell", "proof_root_range", "proof_root_cover", "proof_root_cells"])]
    proof_refine_seed_seat: Vec<String>,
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
    /// 保留期初无人机及恢复进度，每次上线尽量用完计划内实际入库的自然恢复量。
    #[arg(long)]
    drain_natural_drones: bool,
}

const PRESETS: &str = include_str!("../presets.json");

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    id: String,
    name: String,
    description: String,
    options: serde_json::Map<String, serde_json::Value>,
}

fn presets() -> Result<Vec<Preset>> {
    serde_json::from_str(PRESETS).context("invalid built-in base presets")
}

fn load_options(path: Option<&Path>, preset: Option<&str>) -> Result<Options> {
    let mut options = match preset {
        Some(id) => {
            presets()?
                .into_iter()
                .find(|row| row.id == id)
                .with_context(|| format!("unknown base preset {id:?}; use --list-presets"))?
                .options
        }
        None => serde_json::Map::new(),
    };
    if let Some(path) = path {
        const LIMIT: u64 = 1024 * 1024;
        let file = std::fs::File::open(path).with_context(|| format!("read {}", path.display()))?;
        ensure!(file.metadata()?.is_file(), "planning config must be a file");
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT, "planning config exceeds 1 MiB");
        let patch: serde_json::Map<String, serde_json::Value> =
            dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .with_context(|| format!("parse {}", path.display()))?;
        // A different explicit schedule replaces the inherited schedule. An
        // explicitly conflicting pair is not silently resolved by merging.
        if patch.contains_key("shift_hours")
            || patch.contains_key("visit_schedule")
            || patch.contains_key("shift_pattern")
        {
            options.remove("shift_pattern");
            options.remove("visit_schedule");
        }
        if patch.contains_key("max_drones") && !patch.contains_key("drain_natural_drones") {
            options.remove("drain_natural_drones");
        }
        options.extend(patch);
    }
    serde_json::from_value(serde_json::Value::Object(options))
        .context("invalid effective planning config")
}

impl Args {
    fn apply_overrides(&self, options: &mut Options) {
        options.start = self.start_ts.or(options.start);
        options.hours = self.hours.unwrap_or(options.hours);
        options.shift_hours = self.shift_hours.unwrap_or(options.shift_hours);
        if self.shift_hours.is_some() {
            options.shift_pattern.clear();
            options.visit_schedule = None;
        }
        options.beam = self.beam.unwrap_or(options.beam);
        options.branches = self.branches.unwrap_or(options.branches);
        options.refine_rounds = self.refine_rounds.unwrap_or(options.refine_rounds);
        options.gold_reserve = self.gold_reserve.or(options.gold_reserve);
        if let Some(drones) = self.max_drones {
            options.max_drones = drones;
            options.drain_natural_drones = false;
        }
        options.boost_beam = self.boost_beam.unwrap_or(options.boost_beam);
        options.drain_natural_drones |= self.drain_natural_drones;
    }
}

fn load_snapshot(args: &Args) -> Result<serde_json::Value> {
    if let Some(path) = &args.snapshot_db {
        const PARTS: &[&str] = &[
            "status",
            "building",
            "troop",
            "inventory",
            "dungeon",
            "pushFlags",
            "dnExt",
        ];
        let (_, rows) = dtnext_store::read_player_snapshot(path, "1", PARTS)?
            .context("这个存档还没有本机玩家数据，进入游戏后再试")?;
        let mut user = serde_json::Map::new();
        for (name, bytes) in rows {
            let row = dtnext_json::from_slice(&bytes)
                .with_context(|| format!("无法读取存档分区 {name}"))?;
            user.insert(name, row);
        }
        anyhow::ensure!(
            user.get("building")
                .and_then(|row| row.get("roomSlots"))
                .and_then(serde_json::Value::as_object)
                .is_some(),
            "这个存档还没有基建布局，解锁并进入基建后再试"
        );
        return Ok(serde_json::Value::Object(user));
    }
    let save = args
        .save
        .as_ref()
        .expect("clap requires --save or --snapshot-db");
    let bytes = std::fs::read(save).with_context(|| format!("read {}", save.display()))?;
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let mut json: serde_json::Value =
        dtnext_json::from_slice(bytes).context("parse save snapshot")?;
    Ok(match json.get_mut("user") {
        Some(value) if value.is_object() => value.take(),
        _ => json,
    })
}

fn read_proof(path: &Path) -> Result<proof::ReportInput> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let file = std::fs::File::open(path)?;
    ensure!(
        file.metadata()?.is_file(),
        "proof report must be a local file"
    );
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "proof report exceeds 16 MiB");
    dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .context("parse proof report")
}

fn parse_root_range(raw: &str) -> std::result::Result<[usize; 2], String> {
    let (left, right) = raw.split_once(':').ok_or("expected LO:HI (HI exclusive)")?;
    let lo = left.parse::<usize>().map_err(|_| "invalid lower digit")?;
    let hi = right.parse::<usize>().map_err(|_| "invalid upper digit")?;
    if lo >= hi {
        return Err("root cell range requires LO < HI".into());
    }
    Ok([lo, hi])
}

fn main_inner() -> Result<()> {
    let args = Args::parse();
    if args.sample_all_operators {
        let dir = args
            .package
            .as_deref()
            .context("sample requires --package")?;
        let package = Package::open(dir)?;
        dtnext_rules_base::mood::validate_raw_mood_scale(&package)?;
        serde_json::to_writer(
            std::io::stdout().lock(),
            &roster_sample::fixture(&package, args.sample_phase_cap.map(usize::from))?,
        )?;
        println!();
        return Ok(());
    }
    if args.list_presets {
        serde_json::to_writer_pretty(std::io::stdout().lock(), &presets()?)?;
        println!();
        return Ok(());
    }
    if args.show_config {
        let mut options = load_options(args.config.as_deref(), args.preset.as_deref())?;
        args.apply_overrides(&mut options);
        options.validate()?;
        serde_json::to_writer_pretty(std::io::stdout().lock(), &options)?;
        println!();
        return Ok(());
    }
    let verifying = args.verify_optimal_proof.is_some();
    ensure!(
        verifying
            || args.prove_optimal
            || (!args.proof_unpruned
                && args.proof_budget.is_none()
                && args.proof_time_ms.is_none()),
        "proof limit options require --prove-optimal or --verify-optimal-proof"
    );
    let verification = args
        .verify_optimal_proof
        .as_deref()
        .map(read_proof)
        .transpose()?;
    let seed = args.proof_witness.as_deref().map(read_proof).transpose()?;
    let candidate = args
        .proof_policy_candidate
        .as_deref()
        .map(read_proof)
        .transpose()?;
    let live = args.save.as_deref() == Some(Path::new("-"));
    let mut source = None;
    let user = if live {
        ensure!(
            !args.prove_optimal
                && !verifying
                && args.compare.is_empty()
                && !args.check_tree
                && !args.check_quality
                && args.check_seat.is_none(),
            "在线快照只用于日常排班"
        );
        use base64::{engine::general_purpose::STANDARD, Engine};
        const LIMIT: u64 = 8 * 1024 * 1024;
        const WIRE_LIMIT: u64 = 260 * 1024;
        let mut wire = Vec::new();
        std::io::stdin()
            .lock()
            .take(WIRE_LIMIT + 1)
            .read_to_end(&mut wire)?;
        ensure!(wire.len() as u64 <= WIRE_LIMIT, "基建投影超过传输限制");
        let envelope: serde_json::Value =
            dtnext_json::from_slice(&wire).context("无法读取基建快照")?;
        ensure!(envelope["encoding"] == "gzip+base64", "基建投影编码不匹配");
        let expected = envelope["bytes"].as_u64().context("缺少基建投影长度")?;
        ensure!((1..=LIMIT).contains(&expected), "基建投影过大");
        let packed = STANDARD.decode(envelope["payload"].as_str().context("缺少基建投影")?)?;
        let mut data = Vec::new();
        flate2::read::GzDecoder::new(packed.as_slice())
            .take(expected + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() as u64 == expected, "基建快照不完整");
        let mut view: serde_json::Value =
            dtnext_json::from_slice(&data).context("无法读取基建投影")?;
        ensure!(
            view["schema"] == 1
                && view["stateVersion"].is_u64()
                && view["contentHash"].is_string()
                && view["user"]["status"]["uid"] == "1"
                && view["user"]["building"]["roomSlots"].is_object(),
            "基建投影与当前存档不符，请刷新后重试"
        );
        let user = view["user"].take();
        source = Some((view["contentHash"].take(), view["stateVersion"].take()));
        user
    } else {
        load_snapshot(&args)?
    };
    let bytes = Arc::new(serde_json::to_vec(&user)?);
    let state = PlayerState::from_save_shared(Arc::clone(&bytes)).context("load player state")?;
    let dir = args
        .package
        .as_deref()
        .context("planning requires --package")?;
    let package = Package::open(dir).with_context(|| format!("open {}", dir.display()))?;
    dtnext_rules_base::mood::validate_raw_mood_scale(&package)?;
    if let Some((hash, _)) = &source {
        ensure!(
            hash.as_str() == Some(package.content_hash.as_str()),
            "本机服务与所选资源版本不一致，请切换到正在使用的资源"
        );
    }
    let mut resumed = None;
    let input_hash = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(bytes.as_slice())
    );
    let mut report = if args.compare.is_empty() {
        let mut options = match &verification {
            Some(report) => report.configuration.clone(),
            None => load_options(args.config.as_deref(), args.preset.as_deref())?,
        };
        args.apply_overrides(&mut options);
        if let Some(path) = args.resume_day.as_deref() {
            resumed = Some(planner::resume::prepare(
                path,
                &input_hash,
                &state,
                &package,
                &mut options,
            )?);
        }
        anyhow::ensure!(
            !args.proof_trade_first
                || args.proof_root_cover.is_some()
                || args.proof_root_cells.is_some(),
            "--proof-trade-first requires a cursorVersion:5 --proof-root-cover or --proof-root-cells manifest"
        );
        let check = if args.prove_optimal || verifying {
            planner::Check::Proof(proof::Request {
                limit: args.proof_budget.unwrap_or(20_000),
                cursor_version: if args.proof_trade_first { 5 } else { 4 },
                time_limit_ms: args.proof_time_ms,
                unpruned: args.proof_unpruned,
                binding: proof::binding(&bytes, &package, &options)?,
                verification,
                seed,
                resume: args.resume_exploration,
                journal: args.proof_exploration_journal.clone(),
                candidate,
                refine_seed_seats: args.proof_refine_seed_seat,
                root_cell: (!args.proof_root_cell.is_empty() || args.proof_root_range.is_some())
                    .then(|| proof::RootCell {
                        prefix: args.proof_root_cell,
                        next_digit: args.proof_root_range,
                        tail: None,
                    }),
                preparation: None,
            })
        } else if let Some(seat) = args.check_seat {
            planner::Check::Seat(seat)
        } else if args.check_tree {
            planner::Check::Tree
        } else if args.check_quality {
            planner::Check::Exhaustive
        } else {
            planner::Check::None
        };
        match (&args.proof_root_cover, &args.proof_root_cells, check) {
            (Some(path), None, planner::Check::Proof(request)) => {
                proof_cover::verify(path, &state, &package, options, request)?
            }
            (None, Some(path), planner::Check::Proof(request)) => {
                proof_cover::scan(path, &state, &package, options, request)?
            }
            (None, None, check) => match planner::solve(
                resumed.as_ref().map(|(copy, _)| copy).unwrap_or(&state),
                &package,
                options,
                true,
                check,
            ) {
                Ok(result) => result.details.expect("requested a full plan"),
                Err(error) => match error.downcast::<proof::EmptyCell>() {
                    Ok(cell) => cell.report(),
                    Err(other) => return Err(other),
                },
            },
            _ => unreachable!("clap requires --prove-optimal for --proof-root-cover"),
        }
    } else {
        comparison::run(
            &args,
            args.config.as_deref().expect("clap requires --config"),
            &state,
            &package,
        )?
    };
    if report.get("best").is_some() {
        report["snapshotDigest"] = input_hash.into();
    }
    if let Some((_, receipt)) = resumed {
        // 续排副本已经推进至错过的班次，不能将模拟时刻误标为源存档时间。
        report["savedBuildingTs"] = receipt["sourceClock"].clone();
        report["continuation"] = receipt;
    }
    if let Some((_, version)) = source {
        report["liveStateVersion"] = version;
    }
    serde_json::to_writer_pretty(std::io::stdout().lock(), &report)?;
    println!();
    Ok(())
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("dtnext-base-plan", main_inner)
}
