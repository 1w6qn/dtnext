mod analysis;
mod atlas;
mod batch;
mod commands;
mod output;
mod practice;
mod receipt;
mod session;
mod workshop;
use crate::{
    Catalog, DISCLAIMER, Engine, Entry, FPS, Job, MODEL, Observation, Options, Plan, Prepared,
    Settings, Stage, World, read_file,
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use dtnext_plan_stream::{Budget, Command, Event, Quality, Report, Stop, Verified, serve};
use output::{print, publish, write_new};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const PLAN_FILE_LIMIT: u64 = 16 * 1024 * 1024;
const INPUT_LIMIT: u64 = 2 * 1024 * 1024;
const DEFAULT_STAGE: &str = "H8-4";
const PROTECTED: &str = "protected_or_unharmful_target";
const PROTECTED_HINT: &str =
    "本关含需保护或不应作为敌人击杀的单位。当前模型不能验证其生存条件，因此不生成部署方案。";

fn explain(err: anyhow::Error) -> anyhow::Error {
    if err.to_string() == PROTECTED {
        err.context(PROTECTED_HINT)
    } else {
        err
    }
}

#[derive(Parser)]
#[command(
    name = "dtnext-planner",
    version,
    about = "离线逐帧战斗分析和战术搜索。默认运行 solve --stage H8-4。复演结果只代表本地模型。"
)]
struct Cli {
    /// 资源库（含 releases 目录）
    #[arg(long, default_value = "data/resources", global = true)]
    resources: PathBuf,
    /// 指定精确资源发布 ID，默认当前版本
    #[arg(long, global = true)]
    release: Option<String>,
    /// 仅使用匹配版本的本地关卡包
    #[arg(long, default_value = "data/resource-cache/bundles", global = true)]
    cache: PathBuf,
    /// 可选：已安装 PC 游戏目录，仅补读与所选发布匹配的资源
    #[arg(long, global = true)]
    game: Option<PathBuf>,
    /// 使用 motions 生成的同发布动作时标索引。未提供时只分析显式阵容及已核对的专用动作
    #[arg(long, global = true)]
    motion_index: Option<PathBuf>,
    /// 试算用的出场时钟假设，随局面和方案绑定。distill 始终评估全部时钟
    #[arg(long, global = true, value_enum, default_value_t=crate::SpawnClock::default())]
    spawn_clock: crate::SpawnClock,
    /// 试算用的胜利结算时钟。随局面和方案绑定，独立于出场时钟
    #[arg(long,global=true,value_enum,default_value_t=crate::FinishClock::default())]
    finish_clock: crate::FinishClock,
    /// 自有干员列表或已脱敏的 troop.chars 快照；不传则使用基础属性满级池
    #[arg(long, global = true)]
    roster: Option<PathBuf>,
    /// 显式满配试算：满级、满潜、满信赖，满级一技能及排序最前的满级常规模组
    #[arg(long, global = true, conflicts_with = "roster")]
    maxed: bool,
    /// 额外读取集成战略静态地图，不套用当局藏品、难度或主题加成
    #[arg(long, global = true)]
    rogue: bool,
    /// 加载集成战略、活动、生息演算等模式的内容索引，额外效果仍需 --context
    #[arg(long, global = true)]
    modes: bool,
    /// 局内随机种子，独立于搜索用的 --seed。不能与 --variant 同用
    #[arg(long, global = true, allow_negative_numbers = true)]
    battle_seed: Option<i32>,
    /// 局内生效条件 JSON
    #[arg(long,global=true,long_help=crate::context::HELP)]
    context: Option<PathBuf>,
    #[command(subcommand)]
    action: Option<Action>,
}

impl Cli {
    fn settings(&self) -> Settings<'_> {
        Settings {
            resources: &self.resources,
            cache: &self.cache,
            release: self.release.as_deref(),
            game: self.game.as_deref(),
            roster: self.roster.as_deref(),
            maxed: self.maxed,
            rogue: self.rogue,
            modes: self.modes
                || matches!(
                    self.action,
                    Some(Action::Coverage { .. } | Action::Distill { .. })
                ),
        }
    }
}

#[derive(Args)]
struct PlanSource {
    /// 单份计划文件，也可以改用 --library 与 --stage
    #[arg(long, required_unless_present="stage", conflicts_with_all=["stage","library"])]
    plan: Option<PathBuf>,
    /// sweep --out-dir 生成的方案库
    #[arg(long, requires = "stage")]
    library: Option<PathBuf>,
    /// 关卡代码或精确 stageId；按当前发布及阵容取用
    #[arg(long, requires = "library")]
    stage: Option<String>,
}
impl PlanSource {
    fn read(&self, c: &Catalog) -> Result<Plan> {
        match (&self.plan, &self.library, &self.stage) {
            (Some(path), None, None) => load_plan(path),
            (None, Some(dir), Some(stage)) => batch::library_plan(c, c.stage(stage)?, dir),
            _ => bail!("请指定 --plan，或同时指定 --library 和 --stage"),
        }
    }
}

#[derive(Args)]
struct Scenario {
    #[arg(long, default_value = DEFAULT_STAGE)]
    stage: String,
    /// 要固定的假设分支（从 0 开始；默认拒绝含随机组的关卡）
    #[arg(long)]
    variant: Option<u64>,
    #[arg(long)]
    observation: Option<PathBuf>,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            stage: DEFAULT_STAGE.into(),
            variant: None,
            observation: None,
        }
    }
}

#[derive(Args, Default)]
struct Solve {
    #[command(flatten)]
    scenario: Scenario,
    #[arg(long)]
    budget_ms: Option<u64>,
    /// 在搜索计时之外单独复演，输出换人候选、部署前费用和首漏复盘
    #[arg(long)]
    review: bool,
    /// 首个模型可行解复验通过后即返回，未清场的近似解仍只用于诊断
    #[arg(long)]
    first_clear: bool,
    /// 读取上一次的已验证方案；保留已有开局，在同阵容、同关卡尝试改进
    #[arg(long, conflicts_with_all=["observation","lock_plan"])]
    resume_plan: Option<PathBuf>,
    /// 出现此标记文件时在候选边界停下并返回已复验的最好方案；不会修改标记
    #[arg(long)]
    pause_file: Option<PathBuf>,
    /// 只从已验证、同身份方案的前缀继续，不更改锁定动作
    #[arg(long, requires = "lock_through", conflicts_with = "observation")]
    lock_plan: Option<PathBuf>,
    #[arg(long, requires = "lock_plan")]
    lock_through: Option<u32>,
    /// 首个零漏敌解通过后尝试删去多余部署与开技能，逐次重新复验
    #[arg(long)]
    compact: bool,
    /// 输出到新 JSON；不覆盖已有文件
    #[arg(long)]
    out: Option<PathBuf>,
    /// 在终端直接显示部署图与操作表，--out 仍保存完整 JSON
    #[arg(long)]
    sheet: bool,
    #[command(flatten)]
    limits: Options,
}

#[derive(Subcommand)]
enum Action {
    /// 从当前版本本地资源提取原速动作事件与弹速。输出只保存数值和来源，不包含素材
    Motions {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 按录像本体对作战归档去重，核对版本、关卡和可还原的开局输入
    Archives {
        #[arg(long)]
        input: PathBuf,
        /// 用所选内容包解析养成和操作，保留原始时刻及生效帧假设
        #[arg(long)]
        normalize: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 审阅原始作战归档、演习输入、逐帧记录或 battle-truth 目录，列出证据缺口
    Audit {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 离线核对已有原生演习和录像复验结果，按提交时的原始字节检查方案标识
    Receipt {
        /// 提交给演习桥的原始方案文件或含 practice 的完整复验报告
        #[arg(long)]
        practice: PathBuf,
        /// client-solver status 保存的原始 JSON
        #[arg(long)]
        status: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 流式核对两条逐帧记录，报告首个不同的逻辑帧、字段及双方值
    #[command(after_long_help=crate::evidence::FORMAT_HELP)]
    Compare {
        #[arg(long)]
        reference: PathBuf,
        #[arg(long)]
        simulation: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 按完整场次划分实测样本和留出样本，与本地资源核对出怪和伤害
    Distill {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 逐项登记内容和机制，关联同局对照证据，可对比上个发布的覆盖清单
    Coverage {
        #[arg(long)]
        previous: Option<PathBuf>,
        /// 按机制参数边界、同帧交互和独立样本登记适用范围
        #[arg(long,long_help=crate::coverage::MATRIX_HELP)]
        matrix: Option<PathBuf>,
        /// 可重复指定比对报告或本地方案
        #[arg(long)]
        evidence: Vec<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 独立复演一局战斗，可将每一帧的状态、事件和随机结果写入 JSONL
    #[command(after_long_help=crate::frames::INPUT_HELP)]
    Simulate(analysis::Run),
    /// 固定同版同种子的操作，逐项撤去动作或碰撞信息，报告首个变化及其对战果的影响
    Sensitivity {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 分别把同一次主动开技提前一帧、保持不变和推迟一帧，核对最早差异
    Timing {
        #[arg(long, required_unless_present = "input", conflicts_with = "input")]
        plan: Option<PathBuf>,
        /// 使用已有有序操作，无需先经过搜索
        #[arg(long, required_unless_present = "plan")]
        input: Option<PathBuf>,
        /// 从整场第一次开技开始计数，包含锁定开局里的操作
        #[arg(long, default_value_t = 1)]
        skill: usize,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 复演一批独立输入，逐个报告战果与无法执行的原因
    Batch {
        /// 每次指定一个与 simulate 相同的输入文件，可以重复
        #[arg(long, required = true)]
        input: Vec<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 同一批方案对照串行、并行、从头复演和复用开局的战果与耗时
    Bench {
        #[arg(long, required = true)]
        plan: Vec<PathBuf>,
        #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u32).range(1..=64))]
        jobs: u32,
        #[arg(long,default_value_t=3,value_parser=clap::value_parser!(u32).range(1..))]
        repeats: u32,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 统计实际资源覆盖，按需列出关卡或支持的干员
    Catalog {
        #[arg(long)]
        prefix: Option<String>,
        #[arg(long)]
        operators: bool,
    },
    /// 展示分支、权重和连带动作；不同片段里的同名组相互独立
    Variants {
        #[arg(long, default_value = DEFAULT_STAGE)]
        stage: String,
    },
    /// 用一套固定操作搜索和复验指定战斗种子组，未给种子组时枚举假设分支
    Robust {
        #[arg(long, default_value = DEFAULT_STAGE)]
        stage: String,
        #[arg(long,default_value_t=8,value_parser=clap::value_parser!(u32).range(1..=1024))]
        rounds: u32,
        #[command(flatten)]
        seeds: analysis::Seeds,
        /// 所有轮次与所有复验共享一个截止时间
        #[arg(long)]
        budget_ms: Option<u64>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        limits: Options,
    },
    /// 查看地图、波次、警告及指定时刻的阵容和在场敌人
    Inspect(Scenario),
    /// 静态求解；传入时间预算切换为限时模式
    Solve(Solve),
    /// 改动一条部署或技能，逐帧复演，不重新搜索或覆盖原方案
    Adjust(workshop::Edit),
    /// 从本地资源重新加载关卡，按原时间戳严格复验单份结果
    Verify {
        #[command(flatten)]
        plan: PlanSource,
        #[command(flatten)]
        seeds: analysis::Seeds,
        /// 不信任原报告，在同一模型下重新枚举并验证每个分支
        #[arg(long, conflicts_with = "battle_seeds")]
        all_variants: bool,
        /// 从已验证的本机存档方案生成普通演习输入，不连接或启动游戏
        #[arg(long, conflicts_with_all = ["all_variants","battle_seeds"])]
        practice: bool,
    },
    /// 严格复验并在终端显示部署图与按帧操作表
    Show {
        #[command(flatten)]
        plan: PlanSource,
    },
    /// 测量完美解的迟按余量：全程延迟与单次停顿后再继续
    Margin {
        #[command(flatten)]
        plan: PlanSource,
        #[arg(long,default_value_t=6,value_parser=clap::value_parser!(u32).range(1..=180))]
        frames: u32,
    },
    /// 将已复验解推进到指定帧，生成可继续流式规划的观测前缀
    Checkpoint {
        #[command(flatten)]
        plan: PlanSource,
        #[arg(long)]
        tick: u32,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 按关卡 ID 前缀并行扫关；可保存每个完美解并断点复验
    Sweep(batch::Sweep),
    /// 重新复验方案库并删减冗余操作，输出到另一目录，不改动原方案
    Polish(batch::Polish),
    /// 常驻 NDJSON 会话；读入修订号、剩余预算和已执行前缀
    Stream {
        #[arg(long, default_value = DEFAULT_STAGE)]
        stage: String,
        #[arg(long)]
        variant: Option<u64>,
        #[command(flatten)]
        limits: Options,
    },
}

fn micros(d: Duration) -> u64 {
    d.as_micros().min(u64::MAX as u128) as u64
}
fn quality(v: Quality) -> &'static str {
    match v {
        Quality::Perfect => "perfect",
        Quality::Complete => "cleared",
        Quality::Partial => "partial",
    }
}
fn stop(value: Stop) -> &'static str {
    match value {
        Stop::Perfect => "perfect",
        Stop::Exhausted => "exhausted",
        Stop::Infeasible => "infeasible",
        Stop::Deadline => "deadline",
        Stop::Cancelled => "cancelled",
        Stop::Superseded => "superseded",
    }
}
fn budget(start: Instant, ms: Option<u64>) -> Result<Budget> {
    let Some(ms) = ms else {
        return Ok(Budget::unlimited());
    };
    ensure!(
        (1..=86_400_000).contains(&ms),
        "budget_ms 必须在 1–86400000 范围内"
    );
    let d = Duration::from_millis(ms);
    Ok(Budget::since(start, d).with_reserve((d / 8).min(Duration::from_micros(400))))
}
fn get_obs(path: Option<&Path>) -> Result<Observation> {
    let Some(p) = path else {
        return Ok(Observation::default());
    };
    let data = read_file(p, INPUT_LIMIT)?;
    Ok(serde_json::from_slice(
        data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data),
    )?)
}
fn load_plan(path: &Path) -> Result<Plan> {
    let bytes = read_file(path, PLAN_FILE_LIMIT)?;
    let mut v: Value =
        dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
    if let Some(p) = v.get_mut("plan") {
        ensure!(!p.is_null(), "该结果没有经复验的候选");
        v = p.take()
    }
    Ok(serde_json::from_value(v)?)
}

#[derive(Default, Serialize)]
struct Solved {
    scope: &'static str,
    client_verified: bool,
    search_seed: Option<u64>,
    battle_seed: Option<i32>,
    stage: String,
    code: String,
    name: String,
    warnings: Vec<String>,
    max_base: bool,
    maxed: bool,
    placements: usize,
    preparation_us: u64,
    elapsed_us: u64,
    overrun_us: u64,
    first_verified_us: Option<u64>,
    first_clear_us: Option<u64>,
    attempts: u64,
    candidates: u64,
    rejected: u64,
    improvements: u64,
    quality: Option<&'static str>,
    model_clear: bool,
    stop: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'static str>,
    map: Vec<String>,
    frames_per_second: u32,
    guide: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<Value>,
    plan: Option<Plan>,
}
impl Solved {
    fn empty(e: &Entry) -> Self {
        Self {
            scope: DISCLAIMER,
            stage: e.id.clone(),
            code: e.code.clone(),
            name: e.name.clone(),
            stop: "unsupported",
            frames_per_second: FPS,
            ..Self::default()
        }
    }
    fn finish(&mut self, r: Report<Plan, i64>, prep: &Prepared) -> Result<()> {
        self.map = board_map(&prep.stage.board);
        self.elapsed_us = micros(r.elapsed);
        self.overrun_us = micros(r.overrun);
        self.first_verified_us = r.first_verified.map(micros);
        self.first_clear_us = r.first_complete.map(micros);
        self.candidates = r.candidates;
        self.rejected = r.rejected;
        self.improvements = r.improvements;
        self.stop = stop(r.stop);
        if let Some(v) = r.best {
            self.use_plan(&prep.stage, v.plan)?;
        }
        Ok(())
    }
    fn use_plan(&mut self, stage: &Stage, plan: Plan) -> Result<()> {
        self.battle_seed = stage.identity.battle_seed;
        let tier = plan.outcome.end.quality();
        self.quality = Some(quality(tier));
        self.model_clear = tier.is_complete() && plan.assessment.gaps.is_empty();
        if !plan.assessment.gaps.is_empty() {
            self.quality = Some("incomplete");
            self.reason = Some(plan.assessment.gaps.join(", "));
        }
        let mut guide = Vec::with_capacity(plan.actions.len());
        for action in &plan.actions {
            let op = stage.operator(&action.operator)?;
            let member = &op.member;
            let skill = member
                .skill_level
                .filter(|&rank| rank > 0)
                .map(|_| member.skill.unwrap_or(1));
            let seconds = (f64::from(action.tick) / f64::from(FPS) * 100.).round() / 100.;
            guide.push(json!({
                "tick":action.tick, "seconds":seconds, "name":op.name, "id":member.id,
                "phase":member.phase, "level":member.level, "potential_rank":member.potential_rank,
                "module":member.module, "tile":op.tile, "favor_points":member.favor_points,
                "attack":op.attack, "hp":op.hp, "defense":op.defense, "cost":op.cost,
                "row":action.row, "col":action.col, "facing":action.facing,
                "skill":skill, "skill_level":member.skill_level, "income_skill":op.income,
                "combat_skill":op.skill.as_ref().map(|v| v.id())
            }));
        }
        self.guide = guide;
        self.plan = Some(plan);
        Ok(())
    }
}

fn solve(
    c: &Catalog,
    e: &Entry,
    variant: Option<u64>,
    limits: Options,
    ms: Option<u64>,
    input: session::Input,
    compact: bool,
) -> Result<Solved> {
    let start = Instant::now();
    let b = budget(start, ms)?;
    let mut out = Solved::empty(e);
    out.battle_seed = c.battle_seed;
    out.search_seed = Some(limits.seed);
    out.max_base = c.roster().max_base;
    out.maxed = c.roster().maxed;
    let job = match c.prepare(e, variant, &b) {
        Ok(p) => {
            out.warnings = p.stage.warnings.iter().cloned().collect();
            out.placements = p.placements();
            Job::new(p, input.observation, limits, &b)
        }
        Err(err) => {
            out.elapsed_us = micros(start.elapsed());
            out.preparation_us = out.elapsed_us;
            if b.should_stop() {
                out.stop = "deadline";
                out.overrun_us = b.deadline().map_or(0, |t| micros(t.elapsed()))
            } else {
                let reason = err.to_string();
                if reason == PROTECTED {
                    out.hint = Some(PROTECTED_HINT);
                    // Preview raw terrain only. Never remove the protected units or
                    // treat this board as a playable simulation or a validated plan.
                    if let Ok((row, bytes, _)) = c.root(e)
                        && let Ok(board) =
                            crate::map::Board::load(&c.pkg, row, bytes, &mut Default::default())
                    {
                        out.map = board_map(&board);
                    }
                    out.elapsed_us = micros(start.elapsed());
                    out.preparation_us = out.elapsed_us;
                    out.overrun_us = b.deadline().map_or(0, |t| micros(t.elapsed()));
                }
                out.reason = Some(reason);
            }
            return Ok(out);
        }
    };
    let job = match job {
        Ok(job) => job,
        Err(_) if b.should_stop() => {
            out.stop = "deadline";
            out.elapsed_us = micros(start.elapsed());
            out.preparation_us = out.elapsed_us;
            out.overrun_us = b.deadline().map_or(0, |t| micros(t.elapsed()));
            return Ok(out);
        }
        Err(err) => return Err(err),
    };
    let prep = Arc::clone(job.prepared());
    out.preparation_us = micros(start.elapsed());
    // Perfect plans would immediately stop the engine at the first replay.
    // For comparison rounds keep those as the GUI baseline and try fresh seeds.
    let prior = input
        .prior
        .as_ref()
        .filter(|p| p.outcome.end != crate::End::Perfect);
    let mut engine = Engine::build(job, prior, limits.seed);
    let (mut r, reason) = session::search(&mut engine, &b, input.first_clear, input.pause);
    if compact
        && r.stop == Stop::Perfect
        && let Some(best) = &mut r.best
    {
        if let Err(err) = crate::compact(&prep.stage, &mut best.plan, &b)
            && !b.should_stop()
        {
            return Err(err);
        }
        r.elapsed = b.elapsed();
        r.overrun = b.deadline().map_or(Duration::ZERO, |d| d.elapsed());
    }
    out.finish(r, &prep)?;
    if let Some(reason) = reason {
        out.stop = reason;
    }
    out.attempts = u64::from(engine.attempts());
    if let Some(err) = engine.last_error {
        out.reason = Some(err)
    }
    Ok(out)
}

fn board_map(board: &crate::map::Board) -> Vec<String> {
    board
        .tiles
        .chunks(board.cols as usize)
        .rev()
        .map(|row| {
            row.iter()
                .map(|t| {
                    if t.goal {
                        'B'
                    } else if t.origin {
                        'R'
                    } else {
                        match t.deploy {
                            1 => 'g',
                            2 => 'h',
                            3 => '+',
                            _ if t.walk => '.',
                            _ => '#',
                        }
                    }
                })
                .collect::<String>()
        })
        .collect()
}

fn inspect(s: &Stage, obs: &Observation) -> Result<Value> {
    let world = World::inspect(s, obs, &Budget::unlimited())?;
    let devices=s.rules.devices.iter().map(|(&cell,d)|{
        let mut device=json!({"position":s.board.rc(cell),"id":d.id,"skill":d.skill_id,"ready":d.ready,"cost":d.cost});
        match &d.effect {
            crate::rules::DeviceEffect::Emp{attack,stun,mask}=>{
                device["attack"]=json!(attack);
                device["stun_frames"]=json!(stun);
                device["cells"]=json!(mask.cells().map(|p|s.board.rc(p)).collect::<Vec<_>>());
            }
            crate::rules::DeviceEffect::Support{formation}=>{
                device["formation"]=json!(formation.iter().map(|p|json!({"member":s.ops[p.op].member,
                    "position":s.board.rc(p.cell),"facing":p.dir})).collect::<Vec<_>>());
            }
        }
        device
    }).collect::<Vec<_>>();
    let map = board_map(&s.board);
    let areas=s.board.tiles.iter().enumerate().filter(|(_,t)| t.fortification||t.stairs||!t.blowers.is_empty()||t.terrain.reed.is_some())
        .map(|(index,t)|json!({"position":s.board.rc(index as u16),"fortification":t.fortification,"stairs":t.stairs,
        "wind_sources":t.blowers.iter().map(|&(i,_)|s.board.rc(i)).collect::<Vec<_>>(),
        "reed":t.terrain.reed,"initial_camouflage":t.camouflage()})).collect::<Vec<_>>();
    let waves = s
        .waves
        .iter()
        .map(|w| {
            json!({
                "spawns":w.spawns.len(),"schedule":w.spawns,"actions":w.actions,"cues":w.cues,"earliest":w.earliest,"post":w.post,"max_wait":w.max_wait,
            })
        })
        .collect::<Vec<_>>();
    let mut result = json!({"identity":s.identity,"name":s.name,"code":s.code,"warnings":s.warnings,
        "scope":DISCLAIMER,"client_verified":false,"frames_per_second":FPS,
        "map":map,"legend":"从上到下显示，坐标原点在左下。R 入口 B 目标 g 近战 h 高台 + 两用 . 路 # 不可通行",
        "devices":devices,"hangars":s.hangars.iter().map(|&p|s.board.rc(p)).collect::<Vec<_>>(),"predefined_devices":s.rules.predefined_devices,"roadblocks":s.rules.roadblocks,
        "environment":s.rules.environment,
        "fixed_roster":s.fixed_roster,
        "timings":s.ops.iter().zip(&s.timings).filter(|(_,a)|a.attack.is_some()||a.doll.is_some())
            .map(|(op,a)|(&op.member.id,a)).collect::<std::collections::BTreeMap<_,_>>(),
        "locked_cards":s.locked_cards.iter().map(|&i|&s.ops[i].member.id).collect::<Vec<_>>(),
        "predeployed":s.predeployed.iter().map(|p|json!({
            "member":s.ops[p.op].member,"position":s.board.rc(p.cell),"facing":p.dir,
        })).collect::<Vec<_>>(),
        "fixed_members":s.fixed_roster.then(||s.ops.iter().map(|op|&op.member).collect::<Vec<_>>()),
        "draws":s.draws,"assessment":crate::frames::Assessment::new(s,&world),
        "initial_dp":s.rules.dp,"dp_cap":s.rules.cap,"dp_interval":s.rules.interval,"on_kill":s.rules.on_kill,
        "squad":s.rules.squad,"slots":s.rules.limit,"lives":s.rules.hp,"operators":s.ops.len(),
        "max_base":s.max_base,"steering":s.rules.steering,"map_seed":s.map_seed,"expected":s.expected,"tracks":s.tracks.len(),"paths":s.tracks,"waves":waves,
        "enemy_types":s.enemies,"observed":world.view(s)});
    result["ground_routes_for_crates"] = json!(
        s.ground_routes
            .iter()
            .map(|&(a, b)| [s.board.rc(a), s.board.rc(b)])
            .collect::<Vec<_>>()
    );
    result["dp_cap_ceiling"] = s.rules.cap_ceiling.into();
    result["obstacles"] = json!(s.rules.obstacles);
    result["obstacle_presets"] = json!(s.rules.obstacle_presets);
    result["crate_card"] = json!(s.rules.crate_card);
    result["sandbox"] = json!(s.sandbox);
    result["area_effects"] = Value::Array(areas);
    result["opening_summons"] = json!(s.trees);
    result["no_manual_withdraw"] = json!(s.rules.no_manual_withdraw);
    Ok(result)
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Request {
    Submit {
        revision: u64,
        budget_ms: u64,
        #[serde(default)]
        observation: Observation,
    },
    Cancel {
        cancel: u64,
    },
    Quit {
        quit: bool,
    },
}
fn stream(prep: Arc<Prepared>, limits: Options) -> Result<()> {
    let s = &prep.stage;
    print(
        &json!({"event":"ready","identity":s.identity,"scope":DISCLAIMER,"client_verified":false,
        "warnings":s.warnings,"expected":s.expected,"placements":prep.placements()}),
    )?;
    let mut cursor = crate::RollingInput::new(prep);
    serve(
        io::stdin().lock(),
        io::stdout(),
        |job: Job, _b: &Budget, prev: Option<&Verified<Plan, i64>>| {
            Engine::build(job, prev.map(|p| &p.plan), _b.revision())
        },
        |line| -> Result<Command<Job>> {
            let started = Instant::now();
            match serde_json::from_str::<Request>(line.trim_start_matches('\u{feff}'))? {
                Request::Quit { quit: true } => Ok(Command::Quit),
                Request::Quit { quit: false } => bail!("quit 必须为 true"),
                Request::Cancel { cancel } => Ok(Command::Cancel { revision: cancel }),
                Request::Submit {
                    revision,
                    budget_ms,
                    observation,
                } => {
                    let b = budget(started, Some(budget_ms))?.with_reserve(
                        (Duration::from_millis(budget_ms) / 4).min(Duration::from_micros(400)),
                    );
                    match cursor.job(observation, limits, &b) {
                        Ok(input) => Ok(Command::Submit {
                            revision,
                            input,
                            budget: b,
                        }),
                        Err(_) if b.should_stop() => Ok(Command::Expired {
                            revision,
                            budget: b,
                        }),
                        Err(err) => bail!("观测无效：{err:#}"),
                    }
                }
            }
        },
        |event: Event<'_, Plan, i64>| -> Result<String> {
            let item = match event {
                Event::Accepted { revision } => json!({"event":"accepted","revision":revision}),
                Event::Quit => json!({"event":"quit"}),
                Event::Error {
                    line,
                    revision,
                    kind,
                    message,
                } => {
                    json!({"event":"error","line":line,"revision":revision,"kind":kind.as_str(),"message":message})
                }
                Event::Snapshot(v) => json!({"event":"result","revision":v.revision,
                    "improvements":v.improvements,"stop":v.stop.map(stop),"elapsed_us":micros(v.elapsed),
                    "quality":v.best.as_ref().map(|p|quality(p.quality)),
                    "model_clear":v.best.as_ref().is_some_and(|p|p.quality.is_complete() && p.plan.assessment.gaps.is_empty()),
                    "search_seed":limits.seed,
                    "verified_us":v.best.as_ref().map(|p|micros(p.elapsed)),
                    "client_verified":false,"plan":v.best.as_ref().map(|p|&p.plan)}),
            };
            Ok(serde_json::to_string(&item)?)
        },
    )?;
    Ok(())
}

pub fn run_from(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<()> {
    let cli = Cli::parse_from(args);
    if let Some(action) = &cli.action
        && let Some(result) = action.without_catalog()
    {
        return result;
    }
    let started = Instant::now();
    let source = match (&cli.action, cli.motion_index.as_deref()) {
        (Some(Action::Motions { .. }), Some(_)) => {
            anyhow::bail!("提取时不能读取已有的 --motion-index")
        }
        (Some(Action::Motions { .. }), None) => crate::MotionSource::All,
        (_, Some(path)) => crate::MotionSource::Index(path),
        _ => crate::MotionSource::Selected,
    };
    let mut catalog = Catalog::open_with_motions(cli.settings(), source)?;
    catalog.battle_seed = cli.battle_seed;
    catalog.spawn_clock = if matches!(cli.action, Some(Action::Distill { .. })) {
        crate::SpawnClock::Nominal
    } else {
        cli.spawn_clock
    };
    catalog.finish_clock = cli.finish_clock;
    if let Some(path) = cli.context.as_deref() {
        let context: crate::context::BattleContext = analysis::read_json(path)?;
        catalog.context = context.resolved(&catalog.pkg)?;
    }
    let catalog_us = micros(started.elapsed());
    let action = cli
        .action
        .unwrap_or_else(|| Action::Solve(Solve::default()));
    action.execute(catalog, catalog_us, cli.roster.as_deref())
}
