mod adapt;
mod burst;
mod hold;
mod input;
mod level;
mod matrix;
mod model;
mod native_search;
mod opening;
mod operator_data;
mod proposals;
mod report_action;
mod roster;
mod search;
mod simulation;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use anyhow::{ensure, Context, Result};
use clap::Parser;
use model::{Action, Cell, Goal, Placement};
use serde_json::{json, Value};

use input::StageInfo;
use roster::Operator;
use search::Plan;
use simulation::Battle;

const DEFAULT_EVALUATION_BUDGET: u16 = 192;

#[derive(Parser)]
#[command(
    about = "按自有干员的练度搜索关卡的编队与操作",
    after_help = "使用 battle-solver realtime --help 查看逐 tick 原生求解，matrix-list 查看全息作战矩阵关卡，export --help 查看导出方式。"
)]
struct Args {
    /// 关卡编号或 stageId，如 1-7、main_01-07
    #[arg(long)]
    stage: String,
    /// 全息作战矩阵指标总分，使用 --verify-with 或 --draft-index
    #[arg(long, conflicts_with = "custom_content")]
    matrix_score: Option<u16>,
    /// 换用同分的另一组合法指标，从 0 开始
    #[arg(long, requires = "matrix_score")]
    matrix_selection: Option<usize>,
    /// 玩家存档、同步响应、troop 分区或简化练度名单 JSON
    #[arg(long, visible_alias = "save")]
    roster: PathBuf,
    /// LevelData 目录或所选关卡的原始 JSON
    #[arg(long, default_value = "data/levels")]
    levels: PathBuf,
    /// 已索引的 DoctorateNext 内容包，缺省使用当前资源发布
    #[arg(long)]
    package: Option<PathBuf>,
    /// 用于离线验证的自制内容清单 JSON
    #[arg(long, value_name = "JSON", conflicts_with_all = ["verify_with", "draft_index"])]
    custom_content: Option<PathBuf>,
    /// perfect 要求满生命且零漏怪，clear 允许漏怪通关
    #[arg(long, value_enum, default_value = "perfect")]
    goal: Goal,
    /// 最多编入的自有干员数
    #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(u8).range(1..=12))]
    max_squad: u8,
    /// 包含部署和主动开技的玩家操作上限
    #[arg(long, default_value_t = 1024, value_parser = clap::value_parser!(u16).range(1..=1024))]
    max_actions: u16,
    /// 允许最后一次操作的游戏内秒数
    #[arg(long, default_value_t = 3600, value_parser = clap::value_parser!(u16).range(1..=3600))]
    max_seconds: u16,
    /// 离线模拟次数上限，原生搜索时为快速筛选的候选上限
    #[arg(long, default_value_t = DEFAULT_EVALUATION_BUDGET, value_parser = clap::value_parser!(u16).range(1..=2000))]
    max_evaluations: u16,
    /// 原生 worker 目录。可多次指定已准备好所选场景的独立副本并行搜索
    #[arg(long, value_name = "WORKER_DIR")]
    verify_with: Vec<PathBuf>,
    /// 要求使用已配置的外部原生复验器，不允许回退到内置启动脚本
    #[arg(long, requires = "verify_with")]
    external_native_verify: bool,
    /// 优先降低单关原生耗时，在 Windows 为该 worker 请求高性能调度
    #[arg(long, requires = "verify_with")]
    low_latency: bool,
    /// 保存原生复验过程的新目录，缺省在 tmp 下创建
    #[arg(long, requires = "verify_with")]
    native_output: Option<PathBuf>,
    /// 接续本工具以前为同一关卡、练度和种子生成的搜索目录
    #[arg(long, requires = "verify_with")]
    continue_from: Option<PathBuf>,
    /// 原生引擎的随机种子
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    seed: i32,
    /// 仅改变搜索顺序，原生战斗仍使用 --seed
    #[arg(long)]
    search_seed: Option<u64>,
    /// 仅生成第 N 个原生候选，供冻结编队测评使用，N 从 0 开始
    #[arg(long, conflicts_with = "verify_with")]
    draft_index: Option<usize>,
    /// 用同一题面的上一候选目录（candidate.json 和 result.json）修正部署
    #[arg(long, requires = "draft_index")]
    draft_feedback: Option<PathBuf>,
    /// 原生搜索候选预算，达成目标即停止
    #[arg(long, default_value_t = 24, value_parser = clap::value_parser!(u16).range(1..=2000))]
    native_candidates: u16,
    /// 将本次求解结果导出到新目录
    #[arg(long, visible_alias = "export")]
    export_dir: Option<PathBuf>,
    /// 逗号分隔的导出格式 text、maa、battleReplay，默认全部
    #[arg(long, requires = "export_dir")]
    export_format: Option<String>,
    /// 输出可供脚本读取的完整 JSON
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
#[command(
    name = "battle-solver matrix-list",
    about = "列出全息作战矩阵关卡与合法指标组合数"
)]
struct MatrixListArgs {
    #[arg(long)]
    package: Option<PathBuf>,
    #[arg(long, default_value_t = 25)]
    score: u16,
}

fn matrix_list(args: MatrixListArgs) -> Result<ExitCode> {
    let path = input::package_path(args.package.as_deref())?;
    let pkg = dtnext_data::Package::open_tables(path, &[matrix::TABLE])?;
    let stages: Vec<_> = matrix::stages(&pkg)?
        .iter()
        .map(|stage| stage.inventory(args.score))
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "score": args.score, "contentHash": pkg.content_hash, "stages": stages
        }))?
    );
    Ok(ExitCode::SUCCESS)
}

fn member(op: &Operator) -> Value {
    json!({
        "charId": op.char_id, "instId":op.inst_id, "name": op.name, "skinId": op.skin_id, "tmplId": op.tmpl_id,
        "profession": op.profession, "hasAlternateForms": op.has_alternate_forms,
        "phase": op.phase, "level": op.level, "potentialRank": op.potential_rank,
        "favorPercent": op.favor_percent, "favorBattlePhase": op.favor_battle_phase,
        "skillIndex": op.skill_index, "skillId": op.skill_id, "skillName": op.skill_name,
        "skillLevel": op.skill_level, "uniequipId": op.module_id, "uniequipLevel": op.module_level
    })
}

fn report(
    plan: &Plan,
    battle: &Battle<'_>,
    info: &StageInfo,
    args: &Args,
    hash: &str,
    evaluations: usize,
) -> Value {
    let out = &plan.outcome;
    let mut warnings: BTreeSet<_> = battle.stage.warnings.iter().cloned().collect();
    let mut squad = Vec::new();
    for choice in &plan.choices {
        let op = &battle.roster[choice.operator];
        warnings.extend(
            op.limitations
                .iter()
                .map(|text| format!("{} · {text}", op.name)),
        );
        squad.push(member(op));
    }
    if squad.is_empty() {
        if let Some(op) = battle
            .roster
            .iter()
            .find(|op| !battle.stage.excluded.contains(&op.char_id))
        {
            squad.push(member(op));
        }
    }
    let actions: Vec<_> = out.actions.iter().map(|action| match *action {
        Action::Deploy { at, choice } => {
            let op = &battle.roster[choice.operator];
            json!({"type":"deploy", "at":at, "charId":op.char_id, "name":op.name, "cost":op.cost,
                "row":choice.cell.row, "col":choice.cell.col, "direction":choice.direction, "facing":choice.direction.label()})
        }
        Action::Skill { at, operator } => {
            let op = &battle.roster[operator];
            json!({"type":"skill", "at":at, "charId":op.char_id, "name":op.name, "skillId":op.skill_id, "skillName":op.skill_name})
        }
    }).collect();
    json!({
        "status": if out.meets(args.goal, battle.expected) { "predicted" } else { "not-found" },
        "stageId":info.id, "code":info.code, "stageName":info.name, "levelId":info.level_id, "contentHash":hash,
        "mapHeight":battle.stage.map_height, "goal":args.goal, "seed":args.seed, "expectedEnemies":battle.expected, "evaluations":evaluations,
        "squad":squad, "actions":actions, "warnings":warnings, "native":null,
        "prediction":{"killed":out.killed, "leaked":out.leaked, "remainingLife":out.life, "maxLife":battle.stage.life_points,
            "seconds":out.seconds, "finished":out.finished}
    })
}

fn lightweight_report(
    pkg: &dtnext_data::Package,
    stage: &level::Stage,
    choices: &[Vec<Operator>],
    info: &StageInfo,
    args: &Args,
    budget: usize,
) -> Result<Value> {
    let mut roster: Vec<_> = choices.iter().map(|options| options[0].clone()).collect();
    let mut skill_variants = Vec::with_capacity(choices.len());
    for options in choices {
        let start = roster.len();
        roster.extend(
            options
                .iter()
                .skip(1)
                .filter(|op| op.skill.is_some())
                .cloned(),
        );
        skill_variants.push(start..roster.len());
    }
    let upkeep: Vec<_> = roster
        .iter()
        .map(|op| proposals::merchant_upkeep(pkg, op))
        .collect();
    let battle = Battle::new(
        stage,
        &roster,
        &upkeep,
        usize::from(args.max_actions),
        f64::from(args.max_seconds),
    );
    ensure!(battle.expected > 0, "关卡没有可推演的敌人");
    let result = search::search(
        &battle,
        &skill_variants,
        info.squad_limit.min(args.max_squad.into()),
        budget,
        args.goal,
        1,
    );
    Ok(report(
        result.plans.first().context("搜索未产生候选")?,
        &battle,
        info,
        args,
        &pkg.content_hash,
        result.evaluations,
    ))
}

fn external_verifier() -> Result<Option<(PathBuf, PathBuf)>> {
    let node = std::env::var_os("DTNEXT_NATIVE_VERIFY_NODE");
    let script = std::env::var_os("DTNEXT_NATIVE_VERIFY_SCRIPT");
    match (node, script) {
        (None, None) => Ok(None),
        (Some(node), Some(script)) => {
            let node = PathBuf::from(node);
            let script = PathBuf::from(script);
            ensure!(
                node.is_absolute() && node.is_file() && script.is_absolute() && script.is_file(),
                "原生复验 Node 与脚本必须是现有文件的绝对路径"
            );
            Ok(Some((node, script)))
        }
        _ => anyhow::bail!("原生复验 Node 与脚本必须同时设置"),
    }
}

fn verify(worker: &Path, directory: &Path, candidate: &Value, low_latency: bool) -> Result<Value> {
    let mut command = if let Some((node, script)) = external_verifier()? {
        let mut child = Command::new(node);
        child.arg(script);
        child
    } else {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("verify_native.py");
        let mut child = Command::new("python");
        child.arg("-B").arg(script);
        child
    };
    command
        .arg("--worker")
        .arg(worker)
        .arg("--output")
        .arg(directory);
    if low_latency {
        command.arg("--low-latency");
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("启动原生复验适配器")?;
    let sent = serde_json::to_writer(
        child.stdin.take().context("原生复验输入管道不可用")?,
        candidate,
    );
    let output = child.wait_with_output()?;
    sent.context("传递候选编队和操作")?;
    serde_json::from_slice(&output.stdout)
        .with_context(|| format!("原生适配器没有返回有效 JSON（{}）", output.status))
}

fn action_line(raw: &Value) -> String {
    use report_action::{ActionKind, ReportAction};

    let action = ReportAction::read(raw);
    let name = action.name.unwrap_or("");
    let tile = action
        .tile
        .map(|(row, col)| format!("（{row}, {col}）"))
        .unwrap_or_default();
    let description = match action.kind {
        ActionKind::Deploy | ActionKind::TokenDeploy | ActionKind::StageDeploy => {
            let cost = raw["cost"]
                .as_i64()
                .map(|n| format!("，{n} 费"))
                .unwrap_or_default();
            format!("部署 {name}{tile}朝{}{cost}", action.facing.unwrap_or(""))
        }
        ActionKind::TokenRetreat => format!("撤退召唤物 {name}{tile}"),
        ActionKind::Retreat => format!("撤退 {name}"),
        ActionKind::Skill => format!("{name} 开启 {}", action.skill_name.unwrap_or("技能")),
        ActionKind::Other(kind) => format!("{kind} {name}"),
    };
    format!("  {:>6.2} 秒　{description}", action.at)
}

fn show(r: &Value) {
    let message = match r["status"].as_str() {
        Some("verified") => "原生复验通关",
        Some("predicted") => "模拟找到通关方案",
        Some("candidate") => "已生成候选，等待原生验证",
        Some("unverified") => "原生复验未能给出通关结论",
        _ => "本次搜索未找到达标方案",
    };
    println!(
        "{} {}　{}（评估 {} 次）",
        r["code"].as_str().unwrap_or(""),
        r["stageName"].as_str().unwrap_or(""),
        message,
        r["evaluations"]
    );
    if let Some(score) = r["matrixScore"].as_u64() {
        let ids = r["runeList"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        println!("指标评分 {score}　{}", ids.collect::<Vec<_>>().join("、"));
    }
    let p = &r["prediction"];
    if !p.is_null() {
        println!(
            "模拟击杀 {}/{}，漏怪 {}，剩余生命 {}/{}",
            p["killed"], r["expectedEnemies"], p["leaked"], p["remainingLife"], p["maxLife"]
        );
    }
    let native = &r["native"];
    if !native.is_null() {
        if native["battleRank"].is_number() {
            let total = if r["exactEnemyCount"] == false {
                "动态出兵".to_owned()
            } else {
                r["expectedEnemies"].to_string()
            };
            println!(
                "原生结算 {}/{}，漏怪 {}，剩余生命 {}/{}，{} 星",
                native["killedEnemies"],
                total,
                native["missedEnemies"],
                native["remainingLife"],
                native["maxLife"],
                native["battleRank"]
            );
        } else if let Some(err) = native["error"].as_str().or(native["reason"].as_str()) {
            println!("原生复验　{err}");
        }
        println!("复验记录 {}", r["nativeOutput"].as_str().unwrap_or(""));
    }
    if let Some(ms) = r["elapsedMs"].as_u64() {
        println!("搜索耗时 {:.2} 秒", ms as f64 / 1000.0);
    }
    for m in r["squad"].as_array().into_iter().flatten() {
        let skill = m["skillName"]
            .as_str()
            .map(|s| format!("　{s} 等级 {}", m["skillLevel"]))
            .unwrap_or_default();
        println!(
            "  {}　精英 {} 等级 {}{}",
            m["name"].as_str().unwrap_or(""),
            m["phase"],
            m["level"],
            skill
        );
    }
    if r["actions"].as_array().is_some_and(|ops| !ops.is_empty()) {
        println!("操作时间按游戏内秒数，坐标为（行, 列），左下角为（0, 0）");
    }
    for a in r["actions"].as_array().into_iter().flatten() {
        println!("{}", action_line(a));
    }
    for warning in r["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        println!("  · {warning}");
    }
}

fn exporter() -> Command {
    let mut cmd = Command::new("python");
    cmd.args(["-B", "-X", "utf8"])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("export_solution.py"));
    cmd
}

fn run(args: Args) -> Result<ExitCode> {
    let start = Instant::now();
    let exact_native = !args.verify_with.is_empty() || args.draft_index.is_some();
    if args.external_native_verify {
        ensure!(external_verifier()?.is_some(), "尚未配置外部原生复验器");
    }
    let pkg = input::package(
        args.package.as_deref(),
        args.custom_content.as_deref(),
        args.matrix_score.is_some(),
    )?;
    let label = args.stage.trim();
    let info = if let Some(score) = args.matrix_score {
        ensure!(
            exact_native,
            "全息作战矩阵需要 --verify-with 或 --draft-index"
        );
        let stages = matrix::stages(&pkg)?;
        let matches: Vec<_> = stages.iter().filter(|stage| stage.matches(label)).collect();
        let [stage] = matches.as_slice() else {
            anyhow::bail!("请为全息作战矩阵指定唯一的关卡编号或 stageId：{label}");
        };
        StageInfo {
            id: stage.id.clone(),
            code: stage.code.clone(),
            name: stage.name.clone(),
            level_id: stage.level_id.clone(),
            difficulty: 1,
            squad_limit: 12,
            matrix: Some(stage.select(score, args.matrix_selection.unwrap_or_default())?),
        }
    } else {
        input::resolve_stage(&pkg, label, exact_native)?
    };
    let path = input::level_path(&args.levels, &info.level_id)?;
    let raw_level = input::read_json(&path)?;
    if let Some(recorded) = raw_level["levelId"].as_str().filter(|s| !s.is_empty()) {
        ensure!(
            recorded.eq_ignore_ascii_case(&info.level_id),
            "JSON 内的 LevelId 与 {} 不匹配",
            info.level_id
        );
    }
    let save = input::read_roster(&args.roster)?;
    let roster = roster::load_roster(&pkg, &save)?;
    let mut deferred = None;
    // 外部复验器使用原生结果全程搜索，不经过轻量模拟筛选。
    let try_fixed_plan = !args.verify_with.is_empty()
        && external_verifier()?.is_none()
        && args.native_candidates > 1
        && args.continue_from.is_none()
        && info.matrix.is_none();
    let static_stage = if (exact_native && !try_fixed_plan) || level::has_escorts(&raw_level) {
        None
    } else {
        match level::load_stage(&pkg, &raw_level) {
            Ok(stage) => Some(stage),
            Err(_) if exact_native => None,
            Err(error) if error.is::<level::NativeOnly>() => {
                deferred = Some(format!("{error:#}，需用匹配版本的原生 worker 验证候选"));
                None
            }
            Err(error) => return Err(error),
        }
    };
    let skills = roster::skill_options(&pkg, &save, &roster)?;
    let report = if let Some(stage) = static_stage.as_ref().filter(|_| !exact_native) {
        lightweight_report(
            &pkg,
            stage,
            &skills,
            &info,
            &args,
            args.max_evaluations.into(),
        )?
    } else {
        let packed_runes = info
            .matrix
            .as_ref()
            .map_or(&[][..], |selection| selection.packed.as_slice());
        let mut map = level::native_geometry(&pkg, &raw_level, &info, &roster, packed_runes)?;
        map.warnings.extend(deferred);
        native_search::solve(
            &pkg,
            &info,
            &map,
            &skills,
            &args,
            start,
            static_stage.as_ref(),
        )?
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        show(&report);
    }
    if let Some(dir) = &args.export_dir {
        let mut cmd = exporter();
        cmd.arg("-").arg("--out").arg(dir);
        if let Some(formats) = &args.export_format {
            cmd.arg("--format").arg(formats);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .spawn()
            .context("启动操作导出器")?;
        let sent =
            serde_json::to_writer(child.stdin.take().context("导出输入管道不可用")?, &report);
        let status = child.wait()?;
        ensure!(status.success(), "操作导出失败（{status}）");
        sent.context("传递求解结果")?;
    }
    Ok(match report["status"].as_str() {
        Some("predicted" | "verified") => ExitCode::SUCCESS,
        Some("not-found") => ExitCode::from(1),
        _ => ExitCode::from(2),
    })
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let sub = args.next();
    let result = if sub.as_deref().is_some_and(|sub| sub == "export") {
        exporter()
            .args(args)
            .status()
            .context("启动操作导出器")
            .map(|status| {
                if status.success() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(2)
                }
            })
    } else if sub.as_deref().is_some_and(|sub| sub == "realtime") {
        Command::new("python")
            .args(["-B", "-X", "utf8"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("realtime.py"))
            .args(args)
            .status()
            .context("启动逐 tick 原生求解器")
            .map(|status| ExitCode::from(status.code().unwrap_or(2) as u8))
    } else if sub.as_deref().is_some_and(|sub| sub == "matrix-list") {
        matrix_list(MatrixListArgs::parse_from(
            std::iter::once("matrix-list".into()).chain(args),
        ))
    } else {
        run(Args::parse())
    };
    result.unwrap_or_else(|e| {
        eprintln!("battle-solver · {e:#}");
        ExitCode::from(2)
    })
}
