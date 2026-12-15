mod adapt;
mod burst;
mod client_solver;
mod constraints;
mod export;
mod feedback;
mod hold;
mod input;
mod inventory;
mod level;
mod matrix;
mod model;
mod native_search;
mod opening;
mod practice;
mod operator_data;
mod proposals;
mod report_action;
mod revise;
mod roster;
mod search;
mod simulation;
mod tactics;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use model::{Action, Cell, Goal, Placement};
use serde_json::{Value, json};

use input::StageInfo;
use roster::Operator;
use search::Plan;
use simulation::Battle;

const DEFAULT_EVALUATION_BUDGET: u16 = 192;

#[derive(Parser)]
#[command(
    about = "按自有干员的练度搜索关卡的编队与操作",
    after_help = "inventory 输出关卡清单。--run-dir 保存求解结果，practice 执行指定方案并复验。realtime 控制现场策略，matrix-list 查看全息作战矩阵关卡，export 导出作业。"
)]
struct Args {
    /// 关卡编号或 stageId，如 1-7、main_01-07
    #[arg(long)]
    stage: String,
    /// 全息作战矩阵指标总分，使用 --draft-index
    #[arg(long, conflicts_with = "custom_content")]
    matrix_score: Option<u16>,
    /// 换用同分的另一组合法指标，从 0 开始
    #[arg(long, requires = "matrix_score")]
    matrix_selection: Option<usize>,
    /// 玩家存档、同步响应、troop 分区或简化练度名单 JSON
    #[arg(long, visible_alias = "save")]
    roster: PathBuf,
    /// 账号编队约束 JSON，仅供轻量搜索使用。
    #[arg(long)]
    constraints: Option<PathBuf>,
    /// 新建求解记录目录。当前发布和实存档的可演习关卡预测可用于 practice。
    #[arg(long)]
    run_dir: Option<PathBuf>,
    /// 根据同一题面的失败演习重新搜索，可重复指定 attempt 目录。
    #[arg(long, requires = "run_dir", conflicts_with_all = ["draft_index", "custom_content"], value_name = "ATTEMPT")]
    feedback: Vec<PathBuf>,
    /// 保留轻量模型漏怪或未模拟预设装置效果的试跑候选，不视为预测达标。
    #[arg(long, requires = "run_dir", conflicts_with_all = ["draft_index", "custom_content"])]
    native_trial: bool,
    /// 方案操作允许的最大延迟（原生 tick）。
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u16).range(1..=120))]
    window_ticks: u16,
    /// 允许将带 blockFragment 的出兵按静态时序估计，必须在原生演习确认。
    #[arg(long, requires = "run_dir", conflicts_with = "draft_index")]
    estimate_fragments: bool,
    /// LevelData 目录或所选关卡的原始 JSON
    #[arg(long, default_value = "data/levels")]
    levels: PathBuf,
    /// 已索引的 DoctorateNext 内容包，缺省使用当前资源发布
    #[arg(long)]
    package: Option<PathBuf>,
    /// 用于离线验证的自制内容清单 JSON
    #[arg(long, value_name = "JSON", conflicts_with = "draft_index")]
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
    /// 首轮未达标后追加的模拟预算，用于补防、留技和撤退换位。
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=2000))]
    refine_evaluations: u16,
    /// 原生引擎的随机种子
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    seed: i32,
    /// 仅改变搜索顺序，原生战斗仍使用 --seed
    #[arg(long)]
    search_seed: Option<u64>,
    /// 仅生成第 N 个原生候选，供冻结编队测评使用，N 从 0 开始
    #[arg(long)]
    draft_index: Option<usize>,
    /// 用同一题面的上一候选目录（candidate.json 和 result.json）修正部署
    #[arg(long, requires = "draft_index")]
    draft_feedback: Option<PathBuf>,
    /// 将本次求解结果导出到新目录
    #[arg(long, visible_alias = "export")]
    export_dir: Option<PathBuf>,
    /// 逗号分隔的导出格式 text、maa、battleReplay，默认 text,maa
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
    let pkg = input::package_tables(args.package.as_deref(), &[matrix::TABLE])?;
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

fn actions(out: &simulation::Outcome, roster: &[Operator]) -> Vec<Value> {
    out.actions.iter().map(|action| match *action {
        Action::Crate { at, cell, cost } => json!({
            "type":"stageDeploy", "at":at, "charId":"trap_001_crate", "name":"障碍物",
            "cost":cost, "row":cell.row, "col":cell.col, "direction":"up"
        }),
        Action::Retreat { at, choice } => {
            let op = &roster[choice.operator];
            json!({"type":"retreat","at":at,"charId":op.char_id,"name":op.name,
                "row":choice.cell.row,"col":choice.cell.col})
        }
        Action::Deploy { at, choice, cost } => {
            let op = &roster[choice.operator];
            json!({"type":"deploy", "at":at, "charId":op.char_id, "name":op.name, "cost":cost,
                "row":choice.cell.row, "col":choice.cell.col, "direction":choice.direction, "facing":choice.direction.label()})
        }
        Action::Skill { at, operator } => {
            let op = &roster[operator];
            json!({"type":"skill", "at":at, "charId":op.char_id, "name":op.name, "skillId":op.skill_id, "skillName":op.skill_name})
        }
    }).collect()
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
    for &id in &plan.squad {
        let op = &battle.roster[id];
        warnings.extend(
            op.limitations
                .iter()
                .map(|text| format!("{} · {text}", op.name)),
        );
        squad.push(member(op));
    }
    let actions = actions(out, battle.roster);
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
    mut choices: Vec<Vec<Operator>>,
    constraints: &constraints::Constraints,
    info: &StageInfo,
    args: &Args,
    feedback: &feedback::Feedback,
    raw_level: &Value,
    original: &[Operator],
) -> Result<Value> {
    for op in choices.iter_mut().flatten() {
        stage.adjust_operator(op);
    }
    let prepared = constraints.prepare(choices, stage, stage.squad_limit.min(args.max_squad.into()))?;
    let roster = &prepared.roster;
    let upkeep: Vec<_> = roster
        .iter()
        .map(|op| proposals::merchant_upkeep(pkg, op))
        .collect();
    let max_actions = if args.feedback.is_empty() {
        args.max_actions
    } else {
        args.max_actions.min(128)
    };
    let base = stage;
    let evaluate = |stage: &level::Stage, opening: &[Action], budget: usize| -> Result<Value> {
        let mut battle = Battle::new(
            stage,
            roster,
            &upkeep,
            usize::from(max_actions),
            f64::from(args.max_seconds),
            feedback,
        );
        ensure!(battle.expected > 0, "关卡没有可推演的敌人");
        battle.opening = opening;
        if let [Action::Crate { cell, .. }] = opening {
            if feedback.lost_opening() {
                if let Some(wave) = base.waves.first() {
                    battle.crate_deadline = wave.spawns.iter().filter(|spawn| {
                        let route = &base.routes[spawn.route];
                        !route.flying && route.points.iter().any(|p| matches!(p, level::Waypoint::Move(c) if c == cell))
                    }).map(|spawn| f64::from(spawn.time)).fold(f64::from(wave.duration), f64::min);
                }
            }
        }
        battle.opening_cost = opening.iter().map(|a| match a {
            Action::Crate { cost, .. } => *cost as f32,
            _ => 0.0,
        }).sum();
        let mut result = search::search(&battle, &prepared, budget, args.goal, 1);
        let first_pass = result.evaluations;
        let was_complete = result.plans.first().is_some_and(|p| p.outcome.finished);
        if opening.is_empty() {
            tactics::refine(&battle, &prepared, &mut result, args.refine_evaluations.into(), args.goal);
        }
        let mut candidate = report(
            result.plans.first().context("搜索未产生新的候选")?,
            &battle,
            info,
            args,
            &pkg.content_hash,
            result.evaluations,
        );
        candidate["refineEvaluations"] = json!(result.evaluations - first_pass);
        candidate["firstPassFinished"] = json!(was_complete);
        if !stage.trial_mechanics.is_empty() {
            candidate["trialMechanics"] = json!(stage.trial_mechanics);
            candidate["status"] = json!("not-found");
        }
        if !stage.trial_devices.is_empty() {
            candidate["trialDevices"] = json!(stage.trial_devices);
            candidate["status"] = json!("not-found");
        }
        if args.native_trial && candidate["status"] == "not-found"
            && candidate["prediction"]["finished"] == true
            && candidate["actions"].as_array().is_some_and(|actions| !actions.is_empty())
        {
            candidate["status"] = json!("candidate");
            candidate["trialReason"] = json!(if !stage.trial_mechanics.is_empty() {
                "unmodeledMechanics"
            } else if stage.trial_devices.is_empty() {
                "simulationMiss"
            } else {
                "unmodeledDevices"
            });
        }
        Ok(candidate)
    };
    let budget = usize::from(args.max_evaluations);
    let mut layouts = if args.estimate_fragments && budget >= 96 && stage.trial_devices.is_empty() {
        level::crate_variants(pkg, raw_level, info.difficulty)?
    } else {
        Vec::new()
    };
    let spacing = |layout: &level::CrateLayout| layout.redeploy.max(0.25) + 0.5;
    layouts.retain(|layout| {
        let n = layout.cells.len();
        n > 0 && n < args.max_actions.min(128) as usize && layout.cost >= 0
            && layout.cost as f32 * n as f32 <= stage.initial_dp
            && (n - 1) as f64 * spacing(layout) + 0.5 <= f64::from(args.max_seconds)
    });
    // 优先试无装置方案。箱子和干员共享费用、动作和评估预算。
    layouts.truncate((budget / 96).max(1));
    let base_budget = budget / (layouts.len() + 1);
    let mut best = evaluate(stage, &[], base_budget)?;
    let extra = best["refineEvaluations"].as_u64().unwrap() as usize;
    let mut used = best["evaluations"].as_u64().unwrap() as usize - extra;
    let rank = |r: &Value| (
        r["status"] == "predicted", r["status"] == "candidate",
        r["prediction"]["killed"].as_u64(), r["prediction"]["remainingLife"].as_i64(),
    );
    for (i, layout) in layouts.iter().enumerate() {
        if best["status"] == "predicted" || used >= budget {
            break;
        }
        let mut changed = level::load_stage(pkg, &layout.level, true, args.native_trial, info, original)?;
        changed.warnings.push("按开局障碍物全部生效后重新寻路，落地前的行进偏差和装置冷却须实机确认".into());
        let opening: Vec<_> = layout.cells.iter().enumerate().map(|(j, &cell)| {
            Action::Crate { cell, cost: layout.cost, at: 0.5 + j as f64 * spacing(layout) }
        }).collect();
        let candidate = evaluate(&changed, &opening, (budget - used) / (layouts.len() - i))?;
        used += candidate["evaluations"].as_u64().unwrap() as usize;
        if rank(&candidate) > rank(&best) {
            best = candidate;
        }
    }
    best["evaluations"] = json!(used + extra);
    best["refineEvaluations"] = json!(extra);

    if !args.feedback.is_empty() {
        best["feedback"] = serde_json::to_value(&feedback.failures)?;
        best["feedbackSummary"] = feedback.summary();
    }
    Ok(best)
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

struct Account {
    roster: Vec<Operator>,
    skills: Vec<Vec<Operator>>,
    hash: String,
    owned: bool,
}

impl Account {
    fn load(pkg: &dtnext_data::Package, path: &std::path::Path) -> Result<Self> {
        let (save, hash) = input::read_roster(path)?;
        let roster = roster::load_roster(pkg, &save)?;
        let skills = roster::skill_options(pkg, &save, &roster)?;
        Ok(Self { roster, skills, hash, owned: save.chars.is_some() && save.explicit.is_none() })
    }
}

struct Worker {
    release: dtnext_data::resources::OpenedRelease,
    account: Account,
}

// 同一进程只接受一个固定账号的离线任务。各关独立封存，不共享地图、反馈和搜索状态。
fn worker(mut argv: impl Iterator<Item = std::ffi::OsString>) -> Result<ExitCode> {
    use std::io::{BufRead, Write};
    let path = PathBuf::from(argv.next().context("缺少名单路径")?);
    ensure!(argv.next().is_none(), "批量进程只接收名单路径");
    let release = practice::current()?;
    let account = Account::load(release.package.as_ref().context("发布缺少内容包")?, &path)?;
    ensure!(account.owned, "批量演习需要账号实际名单");
    let worker = Worker { release, account };
    for line in std::io::stdin().lock().lines() {
        let options: Vec<String> = serde_json::from_str(&line?)?;
        let args = Args::try_parse_from(std::iter::once("battle-solver".to_owned()).chain(options))?;
        ensure!(args.roster == path && args.run_dir.is_some() && args.package.is_none()
            && args.custom_content.is_none() && args.export_dir.is_none() && args.draft_index.is_none()
            && args.matrix_score.is_none(), "批量题面不一致");
        let code = match practice::solve(args, Some(&worker)) {
            Ok(code) if code == ExitCode::SUCCESS => 0,
            Ok(code) if code == ExitCode::from(1) => 1,
            _ => 2,
        };
        println!("{code}");
        std::io::stdout().flush()?;
    }
    Ok(ExitCode::SUCCESS)
}

fn solve(args: &Args, run: Option<&practice::Run>, worker: Option<&Worker>) -> Result<ExitCode> {
    let exact_native = args.draft_index.is_some();
    let standalone;
    let account;
    let (pkg, data) = if let Some(w) = worker {
        (w.release.package.as_ref().context("发布缺少内容包")?, &w.account)
    } else {
        standalone = input::package(args.package.as_deref(), args.custom_content.as_deref(), args.matrix_score.is_some())?;
        account = Account::load(&standalone, &args.roster)?;
        (&standalone, &account)
    };
    let label = args.stage.trim();
    let info = if let Some(score) = args.matrix_score {
        ensure!(exact_native, "全息作战矩阵需要 --draft-index");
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
    let (raw_level, level_hash) = input::read_level(&path)?;
    if let Some(recorded) = raw_level["levelId"].as_str().filter(|s| !s.is_empty()) {
        ensure!(
            recorded.eq_ignore_ascii_case(&info.level_id),
            "JSON 内的 LevelId 与 {} 不匹配",
            info.level_id
        );
    }
    let roster_hash = &data.hash;
    let constraints = args.constraints.as_deref().map(input::read_json).transpose()?
        .map(serde_json::from_value::<constraints::Constraints>).transpose()?.unwrap_or_default();
    let feedback = if let Some(run) = run {
        run.inputs(args, &info, &pkg, &level_hash, &roster_hash, &constraints)?
    } else {
        feedback::Feedback::default()
    };
    ensure!(args.constraints.is_none() || data.owned,
        "编队约束需要实存档的 troop.chars");
    let roster = &data.roster;
    let mut deferred = None;
    let static_stage = if exact_native || level::has_escorts(&raw_level) {
        None
    } else {
        match level::load_stage(&pkg, &raw_level, args.estimate_fragments, args.native_trial, &info, &roster) {
            Ok(stage) => Some(stage),
            Err(error) if error.is::<level::NativeOnly>() => {
                deferred = Some(format!(
                    "{error:#}，仅生成候选；可在匹配版本的客户端 Lua 演习中另行求解"
                ));
                None
            }
            Err(error) => return Err(error),
        }
    };
    let report = if let Some(stage) = static_stage.as_ref() {
        lightweight_report(
            pkg, stage, data.skills.clone(), &constraints, &info, args, &feedback, &raw_level, roster,
        )?
    } else {
        ensure!(args.feedback.is_empty(), "演习反馈仅支持轻量搜索");
        ensure!(args.constraints.is_none(), "几何候选不支持账号编队约束，拒绝忽略约束。{}",
            deferred.as_deref().unwrap_or("已选草案模式或关卡含护送目标"));
        let packed_runes = info
            .matrix
            .as_ref()
            .map_or(&[][..], |selection| selection.packed.as_slice());
        let mut map = level::native_geometry(&pkg, &raw_level, &info, &roster, packed_runes)?;
        let reason = deferred.unwrap_or_else(|| {
            if exact_native { "指定原生草案".into() } else { "关卡含护送目标".into() }
        });
        map.warnings.push(reason.clone());
        let mut draft = native_search::solve(pkg, &info, &map, &data.skills, args)?;
        draft["draftReason"] = json!(reason);
        draft
    };
    if let Some(run) = run {
        run.result(args, pkg, &report, data.owned, worker.map(|w| &w.release))?;
    }
    if worker.is_none() {
        if args.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            show(&report);
        }
    }
    if let Some(dir) = &args.export_dir {
        export::write_report(&report, dir, args.export_format.as_deref().unwrap_or("text,maa"))?;
    }
    Ok(match report["status"].as_str() {
        Some("predicted" | "verified") => ExitCode::SUCCESS,
        Some("not-found") => ExitCode::from(1),
        _ => ExitCode::from(2),
    })
}

fn main() -> ExitCode {
    let _logging = match dtnext_log::init(dtnext_log::Config::default(), "battle-solver") {
        Ok(guard) => guard,
        Err(error) => { dtnext_log::report_error("battle-solver", &error); return ExitCode::from(2); }
    };
    let mut args = std::env::args_os().skip(1);
    let sub = args.next();
    let result = if sub.as_deref().is_some_and(|sub| sub == "offline-worker") {
        worker(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "inventory") {
        inventory::run(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "practice") {
        practice::execute(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "revise") {
        revise::run(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "export") {
        export::run(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "realtime") {
        client_solver::run(args)
    } else if sub.as_deref().is_some_and(|sub| sub == "matrix-list") {
        matrix_list(MatrixListArgs::parse_from(
            std::iter::once("matrix-list".into()).chain(args),
        ))
    } else {
        practice::solve(Args::parse(), None)
    };
    result.unwrap_or_else(|e| {
        dtnext_log::report_error("battle-solver", &format!("{e:#}"));
        ExitCode::from(2)
    })
}
