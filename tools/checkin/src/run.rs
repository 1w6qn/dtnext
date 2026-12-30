use crate::{
    config::{self, Account, StateFile},
    tasks::{plan, Context as TaskContext, Control, Report, TASKS},
    web,
};
use anyhow::{bail, ensure, Context, Result};
use chrono::Utc;
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
};

mod notify;

#[derive(Parser)]
#[command(
    name = "dtnext-checkin",
    version,
    about = "外部账号自动化 · 仅使用外部账号，不连接本地玩家存档"
)]
struct Cli {
    /// 账号、计划与历史所在目录
    #[arg(
        long,
        global = true,
        env = "DTNEXT_AUTOMATION_HOME",
        default_value = "run/checkin"
    )]
    data_dir: PathBuf,
    /// 输出机器可读的 JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 查看全部任务、配置标记和默认顺序
    Tasks,
    /// 输出内置的账号默认配置
    Defaults,
    /// 执行所选任务。使用 CHECKIN_ACCOUNTS 或 CHECKIN_PHONE / CHECKIN_PASSWORD，也可用 --saved
    Run(Options),
    /// 前台运行本机控制台和定时计划
    Web(Port),
    /// 后台启动本机控制台
    Start(Port),
    /// 查询本机控制台状态
    Status,
    /// 停止当前数据目录对应的服务，取消仍在运行的任务
    Stop {
        #[arg(long)]
        instance: Option<String>,
    },
    /// 从账号备份导入到已初始化的控制台，不启用自动计划
    Import {
        /// 原版 accounts.json，密钥从同目录 master.key 或 CHECKIN_IMPORT_KEY 读取
        #[arg(long)]
        from: PathBuf,
    },
}

#[derive(Args)]
struct Port {
    /// 本机端口
    #[arg(long,env="WEBUI_PORT",default_value_t=8787,value_parser=clap::value_parser!(u16).range(1..))]
    port: u16,
}

#[derive(Args)]
struct Options {
    /// 逗号分隔的任务 ID，仅过滤范围，保留各账号的顺序和开关
    #[arg(long, env = "CHECKIN_ONLY_TASKS")]
    tasks: Option<String>,
    /// 登录并预览，不写入游戏、不发送通知
    #[arg(long)]
    dry_run: bool,
    /// 禁止发送通知
    #[arg(long)]
    no_notify: bool,
    /// JSON 配置，可指定 defaults、accounts、region、keySalt、notify
    #[arg(long, env = "CHECKIN_CONFIG")]
    config: Option<PathBuf>,
    /// 执行已保存且已启用的账号
    #[arg(long,conflicts_with_all=["config","snapshot"])]
    saved: bool,
    /// 仅执行指定账号 ID，可重复指定
    #[arg(long, value_delimiter = ',')]
    account: Vec<String>,
    /// 离线演练，接受玩家 JSON 或带 user 的响应。可在顶层 battleReplays 按关卡 ID 提供含 journal 的录像或压缩录像字符串
    #[arg(long)]
    snapshot: Option<PathBuf>,
    /// 离线演练基准时间，Unix 秒
    #[arg(long, requires = "snapshot")]
    now: Option<i64>,
    /// 保存 Markdown 报告
    #[arg(long, env = "CHECKIN_REPORT_PATH")]
    report: Option<PathBuf>,
    /// 保存 JSON 报告
    #[arg(long, env = "CHECKIN_RESULT_JSON")]
    result: Option<PathBuf>,
}

pub(crate) fn main() -> Result<()> {
    let cli = Cli::parse();
    let dir = std::path::absolute(cli.data_dir)?;
    let host = match cli.command {
        Action::Tasks => {
            if cli.json {
                println!("{}", serde_json::to_string_pretty(TASKS)?);
            } else {
                for t in TASKS {
                    println!(
                        "{:18} {}（{}）  {}",
                        t.id, t.label, t.config_flag, t.description
                    );
                }
            }
            return Ok(());
        }
        Action::Defaults => {
            println!("{}", serde_json::to_string_pretty(&config::defaults())?);
            return Ok(());
        }
        Action::Run(options) => return once(&dir, options, cli.json),
        Action::Import { from } => {
            let count = web::store::import(&dir, &from)?;
            if cli.json {
                println!("{}", json!({"imported":count}));
            } else {
                println!("已导入 {count} 个账号，默认停用。");
            }
            return Ok(());
        }
        Action::Start(p) => web::host::start(&dir, p.port)?,
        Action::Status => web::host::status(&dir)?,
        Action::Stop { instance } => web::host::stop(&dir, instance.as_deref())?,
        Action::Web(p) => return web::serve(&dir, p.port),
    };
    if cli.json {
        println!("{}", serde_json::to_string(&host)?);
    } else if host.pid == 0 {
        println!("控制台已停止 · {}", dir.display());
    } else {
        println!(
            "http://127.0.0.1:{}/ · PID {} · {}",
            host.port,
            host.pid,
            dir.display()
        );
    }
    Ok(())
}

pub(crate) struct Job {
    pub account: Arc<Account>,
    pub control: Arc<Control>,
    pub guard: Option<File>,
}

pub(crate) struct Batch {
    pub dir: PathBuf,
    pub dry: bool,
    pub tasks: Vec<String>,
    pub snapshot: Option<Value>,
    pub now: Option<i64>,
    pub notify: Option<Value>,
    pub test: bool,
    pub state: StateFile,
    pub jobs: Vec<Job>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Results {
    pub started_at: String,
    pub finished_at: String,
    pub reports: Vec<Report>,
    pub notifications: Vec<Value>,
}

impl Results {
    pub(crate) fn failed(&self) -> bool {
        self.reports.iter().any(Report::failed)
    }
    pub(crate) fn markdown(&self) -> String {
        let mut lines = vec![
            "# 明日方舟外部账号自动化".to_string(),
            String::new(),
            format!("{} — {}", self.started_at, self.finished_at),
        ];
        for r in &self.reports {
            lines.push(format!("\n## {}\n", r.account));
            if let Some(ap) = r.before["ap"].as_i64() {
                lines.push(format!(
                    "理智 {ap} → {}　龙门币 {} → {}　合成玉 {} → {}\n",
                    r.after["ap"],
                    r.before["gold"],
                    r.after["gold"],
                    r.before["diamond"],
                    r.after["diamond"]
                ));
            }
            for line in &r.highlights {
                lines.push(format!("> {line}"));
            }
            for s in &r.steps {
                let label = match s.status {
                    "ok" => "完成",
                    "skipped" => "跳过",
                    _ => "失败",
                };
                lines.push(format!("- **{} · {label}**　{}", s.task, s.summary));
                for msg in &s.details {
                    lines.push(format!("  - {msg}"));
                }
            }
        }
        lines.join("\n") + "\n"
    }
}

impl Batch {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(!self.jobs.is_empty(),"没有可用账号，请设置 CHECKIN_ACCOUNTS、CHECKIN_PHONE / CHECKIN_PASSWORD 或使用 --saved");
        for job in &self.jobs {
            plan::resolve(&job.account.config["taskPipeline"], &self.tasks)?;
        }
        Ok(())
    }

    fn execute(&self, job: &Job) -> Result<Report> {
        let account = &job.account;
        let plan = plan::resolve(&account.config["taskPipeline"], &self.tasks)?;
        let local = self.snapshot.is_some();
        let _guard = if local || job.guard.is_some() {
            None
        } else {
            Some(account.acquire(&self.dir)?)
        };
        let state = if local {
            json!({})
        } else {
            self.state.read(&account.state_key)?
        };
        let mut ctx = TaskContext::open(
            account.clone(),
            state,
            job.control.clone(),
            self.dry,
            self.snapshot.clone(),
            self.now,
        )?;
        if !local {
            self.state.store(&account.state_key, &ctx.state)?;
        }
        if self.test {
            ctx.highlight("账号登录与同步成功");
        }
        let mut report = ctx.execute(
            if self.test { &[] } else { &plan },
            (!local).then_some(&self.state),
        )?;
        if job.guard.is_some() && !local {
            report.profile = ctx.planning_data();
        }
        Ok(report)
    }

    pub(crate) fn run(&self) -> Results {
        let started_at = Utc::now().to_rfc3339();
        let concurrency = env::var("CHECKIN_ACCOUNT_CONCURRENCY")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(2)
            .clamp(1, 20);
        let cursor = AtomicUsize::new(0);
        let reports = Mutex::new(Vec::new());
        thread::scope(|scope| {
            for _ in 0..concurrency.min(self.jobs.len()) {
                scope.spawn(|| loop {
                    let i = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some(job) = self.jobs.get(i) else { break };
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        self.execute(job)
                    }));
                    let report = match result {
                        Ok(Ok(report)) => report,
                        Ok(Err(err)) => Report::failure(&job.account, format!("{err:#}")),
                        Err(_) => Report::failure(
                            &job.account,
                            "执行中断，请核对同步数据与本次任务配置".into(),
                        ),
                    };
                    reports.lock().unwrap().push((i, report));
                });
            }
        });
        let mut reports = reports.into_inner().unwrap();
        reports.sort_by_key(|(i, _)| *i);
        let mut result = Results {
            started_at,
            finished_at: Utc::now().to_rfc3339(),
            reports: reports.into_iter().map(|(_, r)| r).collect(),
            notifications: vec![],
        };
        if !self.dry
            && !self.test
            && self.snapshot.is_none()
            && !self.jobs.iter().any(|job| job.control.cancelled())
        {
            if let Some(n) = &self.notify {
                result.notifications = notify::send(n, &result);
            }
        }
        result
    }
}

fn once(dir: &Path, opt: Options, as_json: bool) -> Result<()> {
    let dry =
        opt.dry_run || opt.snapshot.is_some() || env::var("CHECKIN_DRY_RUN").as_deref() == Ok("1");
    let no_notify = opt.no_notify || env::var("CHECKIN_NO_NOTIFY").as_deref() == Ok("1");
    let mut tasks = Vec::new();
    if let Some(names) = opt.tasks {
        tasks = names
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        ensure!(!tasks.is_empty(), "--tasks 至少要有一个任务 ID");
    }
    let snapshot = opt.snapshot.as_deref().map(config::load).transpose()?;
    let (accounts, notify) = if opt.saved {
        web::store::saved(dir)?
    } else {
        let root = config::root_config(opt.config.as_deref())?;
        let mut accounts = config::accounts(&root)?;
        if snapshot.is_some() && accounts.is_empty() {
            let config = config::normalize(&root, &root)?;
            accounts.push(Account::offline(config)?);
        }
        (accounts, root["notify"].clone())
    };
    for id in &opt.account {
        ensure!(
            accounts.iter().any(|a| &a.id == id),
            "账号 {id} 不存在或未启用"
        );
    }
    let jobs: Vec<_> = accounts
        .into_iter()
        .filter(|a| opt.account.is_empty() || opt.account.contains(&a.id))
        .map(|account| Job {
            account: Arc::new(account),
            control: Arc::default(),
            guard: None,
        })
        .collect();
    ensure!(
        snapshot.is_none() || jobs.len() == 1,
        "离线演练仅适用单个账号配置"
    );
    let state = StateFile(
        env::var_os("CHECKIN_STATE_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("state.json")),
    );
    let batch = Batch {
        dir: dir.into(),
        tasks,
        snapshot,
        now: opt.now,
        notify: (!no_notify).then_some(notify),
        dry,
        jobs,
        test: false,
        state,
    };
    batch.validate()?;
    let results = batch.run();
    let markdown = results.markdown();
    if let Some(path) = opt.report {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &markdown).with_context(|| format!("保存报告 {}", path.display()))?;
    }
    if let Some(path) = opt.result {
        config::save(&path, &results)?;
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&results)?);
    } else {
        print!("{markdown}");
    }
    if results.failed() {
        bail!("有账号或任务执行失败，请查看报告");
    }
    Ok(())
}
