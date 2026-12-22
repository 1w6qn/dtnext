#[path = "atlas.rs"]
mod atlas;
#[path = "batch.rs"]
mod batch;
#[path = "workshop.rs"]
mod workshop;
#[path = "practice.rs"]
mod practice;
mod session {
    //! A cooperative stop finishes the current candidate and keeps previously
    //! verified work. A hard cancellation still discards the interrupted result.
    use crate::{
        Engine, Observation, Plan,
        flow::{Budget, Report, Search, Step, Verdict, run},
    };
    use std::{
        cell::Cell,
        path::PathBuf,
        time::{Duration, Instant},
    };

    #[derive(Default)]
    pub(super) struct Input {
        pub observation: Observation,
        pub prior: Option<Plan>,
        pub first_clear: bool,
        pub pause: Option<PathBuf>,
    }

    struct Session<'a> {
        search: &'a mut Engine,
        first_clear: bool,
        pause: Option<PathBuf>,
        checked: Option<Instant>,
        complete: Cell<bool>,
        reason: Option<&'static str>,
    }

    impl Search for Session<'_> {
        type Plan = Plan;
        type Score = i64;
        fn step(&mut self, b: &Budget) -> Step<Plan> {
            if self.complete.get() {
                self.reason = Some("first_clear");
                return Step::Exhausted;
            }
            if let Some(path) = &self.pause
                && self
                    .checked
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(30))
            {
                self.checked = Some(Instant::now());
                if path.is_file() {
                    self.reason = Some("paused");
                    return Step::Exhausted;
                }
            }
            self.search.step(b)
        }
        fn verify(&self, plan: &Plan, b: &Budget) -> Verdict<i64> {
            let verdict = self.search.verify(plan, b);
            if self.first_clear && matches!(&verdict, Verdict::Complete(_)) {
                self.complete.set(true);
            }
            verdict
        }
    }

    pub(super) fn search(
        engine: &mut Engine,
        b: &Budget,
        first_clear: bool,
        pause: Option<PathBuf>,
    ) -> (Report<Plan, i64>, Option<&'static str>) {
        if !first_clear && pause.is_none() {
            return (run(engine, b, |_| {}), None);
        }
        let mut session = Session {
            search: engine,
            first_clear,
            pause,
            checked: None,
            complete: Cell::new(false),
            reason: None,
        };
        let result = run(&mut session, b, |_| {});
        (result, session.reason)
    }
}
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use dtnext_plan_stream::{Budget, Command, Event, Quality, Report, Stop, Verified, serve};
use crate::{
    Catalog, DISCLAIMER, Engine, Entry, FPS, Job, MODEL, Observation, Options, Plan, Prepared,
    Settings, Stage, World, read_file,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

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
    about = "DTNext 离线战斗规划。默认运行 solve --stage H8-4；仅在本地模型中复验，不连接客户端或服务器。"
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
    /// 自有干员列表或已脱敏的 troop.chars 快照；不传则使用基础属性满级池
    #[arg(long, global = true)]
    roster: Option<PathBuf>,
    /// 显式满配试算：满级、满潜、满信赖，满级一技能及排序最前的满级常规模组
    #[arg(long, global = true, conflicts_with = "roster")]
    maxed: bool,
    /// 额外读取集成战略静态地图，不套用当局藏品、难度或主题加成
    #[arg(long, global = true)]
    rogue: bool,
    #[command(subcommand)]
    action: Option<Action>,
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

#[derive(Args, Default)]
struct Scenario {
    #[arg(long, default_value = DEFAULT_STAGE)]
    stage: String,
    /// 要固定的假设分支（从 0 开始；默认拒绝含随机组的关卡）
    #[arg(long)]
    variant: Option<u64>,
    #[arg(long)]
    observation: Option<PathBuf>,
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
    /// 搜索一份固定时序，逐一复验全部假设分支，不能证实就不返回计划
    Robust {
        #[arg(long, default_value = DEFAULT_STAGE)]
        stage: String,
        #[arg(long,default_value_t=8,value_parser=clap::value_parser!(u32).range(1..=1024))]
        rounds: u32,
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
        /// 不信任原报告，在同一模型下重新枚举并验证每个分支
        #[arg(long)]
        all_variants: bool,
        /// 从已验证的本机存档方案生成普通演习输入，不连接或启动游戏
        #[arg(long, conflicts_with = "all_variants")]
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
    const PLAN_FILE_LIMIT: u64 = 16 * 1024 * 1024;
    let bytes = read_file(path, PLAN_FILE_LIMIT)?;
    let mut v: Value =
        dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
    if let Some(p) = v.get_mut("plan") {
        ensure!(!p.is_null(), "该结果没有经复验的候选");
        v = p.take()
    }
    Ok(serde_json::from_value(v)?)
}
fn write_new(path: &Path, data: &impl Serialize) -> Result<()> {
    publish(path, |out| {
        serde_json::to_writer_pretty(&mut *out, data)?;
        out.write_all(b"\n")?;
        Ok(())
    })
}
fn publish(path: &Path, emit: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let file = path
        .file_name()
        .context("缺少输出文件名")?
        .to_str()
        .context("需要 UTF-8 文件名")?;
    let temp = path.with_file_name(format!(".{file}.{}.part", std::process::id()));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| -> Result<()> {
        emit(&mut out)?;
        out.sync_all()?;
        drop(out);
        // Publish only complete results without racing another run or replacing
        // a file supplied by the player.
        fs::hard_link(&temp, path).context("输出路径已存在或文件系统不支持原子发布")?;
        Ok(())
    })();
    let cleanup = fs::remove_file(&temp);
    result?;
    cleanup?;
    Ok(())
}
fn print(v: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, v)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

#[derive(Default, Serialize)]
struct Solved {
    scope: &'static str,
    client_verified: bool,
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
            self.quality = Some(quality(v.quality));
            self.model_clear = v.quality.is_complete();
            self.use_plan(&prep.stage, v.plan)?;
        }
        Ok(())
    }
    fn use_plan(&mut self, stage: &Stage, plan: Plan) -> Result<()> {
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
                    if let Ok((row, _, _)) = c.root(e)
                        && let Ok(board) = crate::map::Board::load(row, &mut Default::default())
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
    let world = World::observe(s, obs, &Budget::unlimited())?;
    let map = board_map(&s.board);
    let waves = s
        .waves
        .iter()
        .map(|w| {
            json!({
                "spawns":w.spawns.len(),"earliest":w.earliest,"post":w.post,"max_wait":w.max_wait,
            })
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"identity":s.identity,"name":s.name,"code":s.code,"warnings":s.warnings,
        "scope":DISCLAIMER,"client_verified":false,"frames_per_second":FPS,
        "map":map,"legend":"从上到下显示，坐标原点在左下；R 入口 B 目标 g 近战 h 高台 + 两用 . 路 # 不可通行",
        "initial_dp":s.rules.dp,"dp_cap":s.rules.cap,"dp_interval":s.rules.interval,"on_kill":s.rules.on_kill,
        "squad":s.rules.squad,"slots":s.rules.limit,"lives":s.rules.hp,"operators":s.ops.len(),
        "max_base":s.max_base,"expected":s.expected,"tracks":s.tracks.len(),"waves":waves,
        "enemy_types":s.enemies,"observed":world.view(s)}),
    )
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
                    "model_clear":v.best.as_ref().is_some_and(|p|p.quality.is_complete()),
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
    let started = Instant::now();
    let c = Catalog::open(Settings {
        resources: &cli.resources,
        cache: &cli.cache,
        release: cli.release.as_deref(),
        game: cli.game.as_deref(),
        roster: cli.roster.as_deref(),
        maxed: cli.maxed,
        rogue: cli.rogue,
    })?;
    let cold = micros(started.elapsed());
    let action = cli.action.unwrap_or_else(|| {
        let mut solve = Solve::default();
        solve.scenario.stage = DEFAULT_STAGE.into();
        Action::Solve(solve)
    });
    match action {
        Action::Catalog { prefix, operators } => {
            let mut v = json!({"model":MODEL,"scope":DISCLAIMER,"catalog_us":cold,
                "release":c.release,"version":c.version,"package":c.package_hash(),"coverage":c.inventory,
                "roster_hash":c.roster().hash,"max_base":c.roster().max_base,"maxed":c.roster().maxed});
            if let Some(prefix) = prefix {
                v["stages"] = json!(
                    c.entries
                        .values()
                        .filter(|e| e.id.starts_with(&prefix))
                        .collect::<Vec<_>>()
                )
            }
            if operators {
                v["operators"] = json!(c.roster().ops);
                v["omitted"] = json!(c.roster().omitted)
            }
            print(&v)?
        }
        Action::Variants { stage } => {
            let (identity, deck) = c.variants(&stage, &Budget::unlimited())?;
            print(
                &json!({"identity":identity,"scope":DISCLAIMER,"client_verified":false,
                "assumption":crate::variants::ASSUMPTION,
                "max_exhaustive_cases":crate::variants::MAX_CASES,"deck":deck}),
            )?
        }
        Action::Robust {
            stage,
            limits,
            rounds,
            budget_ms,
            out,
        } => {
            let b = budget(Instant::now(), budget_ms)?;
            let report = crate::variants::robust(&c, &stage, limits, rounds, &b)?;
            if let Some(path) = out {
                write_new(&path, &report)?
            }
            print(&report)?
        }
        Action::Inspect(input) => {
            let e = c.stage(&input.stage)?;
            let s =
                Stage::load_variant(&c, e, &Budget::unlimited(), input.variant).map_err(explain)?;
            print(&inspect(&s, &get_obs(input.observation.as_deref())?)?)?
        }
        Action::Solve(config) => {
            let Scenario {
                stage,
                variant,
                observation,
            } = config.scenario;
            let prior = config.resume_plan.as_deref().map(load_plan).transpose()?;
            let obs = if let Some(plan) = &prior {
                ensure!(
                    plan.identity.stage == c.stage(&stage)?.id && plan.identity.variant == variant,
                    "继续搜索时关卡或分支不符"
                );
                c.verify(plan, &Budget::unlimited())?;
                plan.observation.clone()
            } else if let (Some(path), Some(tick)) = (config.lock_plan, config.lock_through) {
                let old = load_plan(&path)?;
                ensure!(
                    old.identity.stage == c.stage(&stage)?.id && old.identity.variant == variant,
                    "锁定开局与当前关卡或分支不符"
                );
                let budget = Budget::unlimited();
                let s = c.plan_stage(&old, &budget)?;
                old.checkpoint(&s, tick, &budget)?
            } else {
                get_obs(observation.as_deref())?
            };
            let mut solved = solve(
                &c,
                c.stage(&stage)?,
                variant,
                config.limits,
                config.budget_ms,
                session::Input {
                    observation: obs,
                    prior,
                    first_clear: config.first_clear,
                    pause: config.pause_file,
                },
                config.compact,
            )?;
            if config.review
                && let Some(plan) = &solved.plan
            {
                let s = c.plan_stage(plan, &Budget::unlimited())?;
                workshop::review(&s, &mut solved)?;
            }
            if let Some(path) = config.out {
                write_new(&path, &solved)?
            }
            if config.sheet {
                if let Some(plan) = &solved.plan {
                    let s = c.verify(plan, &Budget::unlimited())?;
                    crate::sheet(&s, plan)?;
                } else {
                    writeln!(
                        io::stdout().lock(),
                        "{} [{}] · 未得到可复验方案：{}",
                        solved.code,
                        solved.stop,
                        solved
                            .hint
                            .or(solved.reason.as_deref())
                            .unwrap_or("限时内没有完成复验")
                    )?;
                }
            } else {
                let mut v = serde_json::to_value(solved)?;
                v["catalog_us"] = json!(cold);
                print(&v)?;
            }
        }
        Action::Adjust(edit) => print(&edit.apply(&c)?)?,
        Action::Verify {
            plan,
            all_variants: true,
            ..
        } => {
            let p = plan.read(&c)?;
            let cert = crate::variants::verify_all(&c, &p, &Budget::unlimited())?;
            print(&json!({"scope":DISCLAIMER,"client_verified":false,
                "verified":cert.all_model_perfect,"identity":p.identity,"certificate":cert}))?;
            ensure!(cert.all_model_perfect, "not_all_variants_perfect");
        }
        Action::Verify {
            plan,
            all_variants: false,
            practice,
        } => {
            let p = plan.read(&c)?;
            let b = Budget::unlimited();
            let s = c.verify(&p, &b)?;
            let mut result = json!({"verified":true,"client_verified":false,"scope":DISCLAIMER,
                "identity":p.identity,"warnings":s.warnings,"actions":p.actions.len(),"skills":p.skills.len(),
                "outcome":p.outcome,"fingerprint":p.fingerprint,"replay_us":micros(b.elapsed())});
            if practice {
                result["practice"] = practice::seal(
                    &c,
                    &s,
                    &p,
                    cli.roster
                        .as_deref()
                        .context("演习需指定所选存档的 --roster 快照")?,
                )?;
            }
            print(&result)?
        }
        Action::Show { plan } => {
            let p = plan.read(&c)?;
            let b = Budget::unlimited();
            let s = c.verify(&p, &b)?;
            crate::sheet(&s, &p)?
        }
        Action::Margin { plan, frames } => {
            let p = plan.read(&c)?;
            let b = Budget::unlimited();
            let s = c.plan_stage(&p, &b)?;
            print(&crate::margin(&s, &p, frames, &b)?)?
        }
        Action::Checkpoint { plan, tick, out } => {
            let p = plan.read(&c)?;
            let b = Budget::unlimited();
            let s = c.plan_stage(&p, &b)?;
            let obs = p.checkpoint(&s, tick, &b)?;
            if let Some(path) = out {
                write_new(&path, &obs)?
            }
            print(&obs)?
        }
        Action::Stream {
            stage,
            variant,
            limits,
        } => {
            let b = Budget::unlimited();
            let p = c
                .stage(&stage)
                .and_then(|e| c.prepare(e, variant, &b))
                .map_err(explain)?;
            drop(c);
            stream(p, limits)?
        }
        Action::Polish(config) => {
            let mut summary = batch::polish(&c, config)?;
            summary["catalog_us"] = json!(cold);
            print(&summary)?;
            ensure!(
                summary["errors"].as_array().is_some_and(Vec::is_empty),
                "部分方案复验或写出失败，详见 errors"
            );
        }
        Action::Sweep(config) => {
            let mut summary = batch::execute(&c, config)?;
            summary["catalog_us"] = json!(cold);
            print(&summary)?
        }
    }
    Ok(())
}
