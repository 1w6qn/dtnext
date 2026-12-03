#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod service;

use anyhow::{Context as _, Result, ensure};
use backend::{Event, Job, Release};
use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder, px, rgb, size,
};
use gpui_component::{
    Disableable, Root, Theme, ThemeMode,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

const BG: u32 = 0x0d1523;
const PANEL: u32 = 0x142136;
const SURFACE: u32 = 0x1d2c43;
const TEXT: u32 = 0xe6eefb;
const MUTED: u32 = 0x9fb3ce;
const BLUE: u32 = 0x3272cc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Launch,
    Releases,
    History,
    Solve,
    Replay,
    Planner,
    Inspection,
    Maintenance,
    Backups,
    Client,
}
const NAV: [(Page, &str); 10] = [
    (Page::Launch, "00　本机服务"),
    (Page::Releases, "01　资源发布"),
    (Page::Solve, "02　战斗求解"),
    (Page::Replay, "03　回放检查"),
    (Page::Planner, "04　基建规划"),
    (Page::Inspection, "05　只读诊断"),
    (Page::History, "06　历史活动"),
    (Page::Maintenance, "07　项目维护"),
    (Page::Backups, "08　存档备份"),
    (Page::Client, "09　客户端"),
];
#[derive(Clone, Copy)]
enum Field {
    GamePort,
    ManagePort,
    Regulation,
    GameDir,
    PluginId,
    ReleaseRoot,
    AssetProfile,
    HistorySearch,
    HistoryActivity,
    HistorySlot,
    HistoryDay,
    PlayerUid,
    BackupId,
    ImportFile,
    RoomKey,
    Stage,
    Roster,
    Levels,
    Worker,
    Scratch,
    Budget,
    Seed,
    Replay,
    Save,
    Plan,
}
#[derive(Clone, Copy)]
enum ReportKind {
    Solve,
    Plan,
    History,
    HistoryCheck,
    Inspection,
    RoomList,
    AssetAudit,
    BuildTools,
    BuildSolver,
    BackupPreview,
    ImportPreview,
    Mutation,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum BackupAction {
    Create,
    Restore,
    Delete,
}
struct BackupPlan {
    action: BackupAction,
    owner: u32,
    uid: String,
    id: String,
    guard: Option<String>,
    approved: bool,
}
impl BackupAction {
    fn label(self) -> &'static str {
        match self {
            Self::Create => "创建备份",
            Self::Restore => "恢复备份（先备份当前档）",
            Self::Delete => "仅删除备份，不删除存档",
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Create => "backup-create",
            Self::Restore => "backup-restore",
            Self::Delete => "backup-delete",
        }
    }
}

struct HistoryLaunch {
    release: String,
    activity: String,
    slot: String,
    day: String,
    rewards: bool,
    standalone: bool,
    verified: Option<(i64, String)>,
}

struct ImportPlan {
    owner: u32,
    uid: String,
    file: PathBuf,
    hash: Option<String>,
    existed: bool,
}

struct Running {
    job: Job,
    path: PathBuf,
    kind: ReportKind,
}

struct Desktop {
    repo: PathBuf,
    page: Page,
    releases: Vec<Release>,
    selected: usize,
    service: Option<service::LocalService>,
    service_status: String,
    maxed: bool,
    allow_save_writes: bool,
    backup_id: Entity<InputState>,
    backup_plan: Option<BackupPlan>,
    import_file: Entity<InputState>,
    import_plan: Option<ImportPlan>,
    game_port: Entity<InputState>,
    manage_port: Entity<InputState>,
    regulation: Entity<InputState>,
    game_dir: Entity<InputState>,
    plugin_id: Entity<InputState>,
    release_root: Entity<InputState>,
    asset_profile: Entity<InputState>,
    history_search: Entity<InputState>,
    history_activity: Entity<InputState>,
    history_slot: Entity<InputState>,
    history_day: Entity<InputState>,
    history_rewards: bool,
    history_standalone: bool,
    history_starting_roster: bool,
    history_launch: Option<HistoryLaunch>,
    history_results: Vec<(String, String)>,
    history_filter: String,
    player_uid: Entity<InputState>,
    room_key: Entity<InputState>,
    room_cursor: Option<String>,
    stage: Entity<InputState>,
    roster: Entity<InputState>,
    levels: Entity<InputState>,
    worker: Entity<InputState>,
    scratch: Entity<InputState>,
    budget: Entity<InputState>,
    seed: Entity<InputState>,
    replay: Entity<InputState>,
    save: Entity<InputState>,
    plan: Entity<InputState>,
    perfect: bool,
    running: Option<Running>,
    output_dir: Option<PathBuf>,
    report: Vec<String>,
    status: String,
}

fn launch_value(key: &str) -> String {
    std::env::var(format!("DTNEXT_GUI_{key}")).unwrap_or_default()
}
fn launch_path(key: &str) -> Result<Option<PathBuf>> {
    let value = launch_value(key);
    (!value.is_empty())
        .then(|| backend::local(&value))
        .transpose()
}
fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}
fn input(
    window: &mut Window,
    cx: &mut App,
    hint: &'static str,
    text: String,
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
    if !text.is_empty() {
        input.update(cx, |input, cx| input.set_value(text, window, cx));
    }
    input
}

impl Desktop {
    fn new(repo: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let releases = repo.join("data/resources");
        let empty = String::new();
        let mut this = Self {
            repo,
            page: Page::Launch,
            releases: Vec::new(),
            selected: 0,
            service: None,
            service_status: "未启动".into(),
            maxed: launch_value("MAXED") == "1",
            allow_save_writes: false,
            backup_id: input(window, cx, "32 位备份 ID", empty.clone()),
            backup_plan: None,
            import_file: input(window, cx, "选择非 C 盘的存档 JSON", empty.clone()),
            import_plan: None,
            game_port: input(
                window,
                cx,
                "游戏端口",
                std::env::var("DTNEXT_GUI_GAMEPORT").unwrap_or_else(|_| "18443".into()),
            ),
            manage_port: input(
                window,
                cx,
                "管理端口",
                std::env::var("DTNEXT_GUI_MANAGEPORT").unwrap_or_else(|_| "18444".into()),
            ),
            regulation: input(
                window,
                cx,
                "可选：与所选发布匹配的卫戍规程 JSON",
                launch_value("REGULATIONPATH"),
            ),
            game_dir: input(window, cx, "可留空自动检测", launch_value("GAMEDIR")),
            plugin_id: input(window, cx, "例如 frame-rate 或 maa", empty.clone()),
            release_root: input(
                window,
                cx,
                "资源发布根目录",
                std::env::var("DTNEXT_GUI_RELEASEROOT").unwrap_or_else(|_| path_text(&releases)),
            ),
            asset_profile: input(window, cx, "可选：现有分发 TOML，不应用", empty.clone()),
            history_search: input(window, cx, "搜索活动名称或 ID", empty.clone()),
            history_activity: input(window, cx, "活动 ID", empty.clone()),
            history_slot: input(window, cx, "存档槽名", "default".into()),
            history_day: input(window, cx, "留空继续已有进度；否则 1–366", empty.clone()),
            history_rewards: false,
            history_standalone: false,
            history_starting_roster: false,
            history_launch: None,
            history_results: Vec::new(),
            history_filter: String::new(),
            player_uid: input(window, cx, "玩家 UID", empty.clone()),
            room_key: input(window, cx, "卫戍房间号或玩家 UID", empty.clone()),
            room_cursor: None,
            stage: input(window, cx, "例如 1-7 或 main_01-07", empty.clone()),
            roster: input(window, cx, "存档或干员名单 JSON", empty.clone()),
            levels: input(window, cx, "同版本 LevelData 目录或 JSON", empty.clone()),
            worker: input(window, cx, "独立原生 Worker 目录", empty.clone()),
            scratch: input(
                window,
                cx,
                "独立的非 C 盘临时目录",
                std::env::var("DTNEXT_WORKER_SCRATCH").unwrap_or_default(),
            ),
            budget: input(window, cx, "1–24", "4".into()),
            seed: input(window, cx, "原生战斗种子", "17".into()),
            replay: input(window, cx, "Journal 或原生结果 JSON", empty.clone()),
            save: input(window, cx, "用于规划的只读存档 JSON", empty.clone()),
            plan: input(window, cx, "可选：规划配置 JSON", empty),
            perfect: false,
            running: None,
            output_dir: None,
            report: Vec::new(),
            status: String::new(),
        };
        this.refresh_releases(cx);
        this
    }

    fn field(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::GamePort => &self.game_port,
            Field::ManagePort => &self.manage_port,
            Field::Regulation => &self.regulation,
            Field::GameDir => &self.game_dir,
            Field::PluginId => &self.plugin_id,
            Field::ReleaseRoot => &self.release_root,
            Field::AssetProfile => &self.asset_profile,
            Field::HistorySearch => &self.history_search,
            Field::HistoryActivity => &self.history_activity,
            Field::HistorySlot => &self.history_slot,
            Field::HistoryDay => &self.history_day,
            Field::PlayerUid => &self.player_uid,
            Field::BackupId => &self.backup_id,
            Field::ImportFile => &self.import_file,
            Field::RoomKey => &self.room_key,
            Field::Stage => &self.stage,
            Field::Roster => &self.roster,
            Field::Levels => &self.levels,
            Field::Worker => &self.worker,
            Field::Scratch => &self.scratch,
            Field::Budget => &self.budget,
            Field::Seed => &self.seed,
            Field::Replay => &self.replay,
            Field::Save => &self.save,
            Field::Plan => &self.plan,
        }
    }
    fn value(&self, field: Field, cx: &App) -> String {
        self.field(field).read(cx).value().trim().to_owned()
    }
    fn refresh_releases(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.service.is_some() {
            return;
        }
        self.history_results.clear();
        let old = self.releases.get(self.selected).map(|r| r.id.clone());
        match backend::local(&self.value(Field::ReleaseRoot, cx))
            .and_then(|p| backend::releases(&p))
        {
            Ok(index) => {
                self.selected = index
                    .all
                    .iter()
                    .position(|r| Some(&r.id) == old.as_ref())
                    .unwrap_or(index.selected);
                self.releases = index.all;
                self.status = format!(
                    "发现 {} 个发布，跳过 {} 个无效发布。",
                    self.releases.len(),
                    index.rejected
                );
            }
            Err(e) => {
                self.releases.clear();
                self.selected = 0;
                self.status = format!("{e:#}");
            }
        }
        cx.notify();
    }
    fn release(&self) -> Result<&Release> {
        self.releases
            .get(self.selected)
            .context("请先在资源发布页选择同版本的内容包")
    }
    fn choose(
        &mut self,
        field: Field,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some("选择".into()),
        });
        let input = self.field(field).clone();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = picker.await {
                    if let Some(path) = paths.first() {
                        let selected = path_text(path);
                        let _ = cx.update(|window, cx| {
                            input.update(cx, |input, cx| input.set_value(selected, window, cx));
                        });
                    }
                }
            })
            .detach();
    }
    fn open_report(&self, cx: &App) {
        if let Some(path) = &self.output_dir {
            cx.reveal_path(path);
        }
    }

    fn history_package(&self) -> Result<PathBuf> {
        if let Some(p) = launch_path("PACKAGE")? {
            ensure!(
                p.join("manifest.json").is_file(),
                "没有找到历史内容包 manifest.json"
            );
            return Ok(p);
        }
        Ok(self.release()?.package.clone())
    }
    fn history_server(&self) -> Result<PathBuf> {
        let exe =
            launch_path("SERVEREXE")?.unwrap_or_else(|| self.repo.join("target/debug/dtnext.exe"));
        ensure!(exe.is_file(), "缺少 dtnext.exe，请先构建服务");
        Ok(exe)
    }
    fn history_root(&self, standalone: bool) -> Result<PathBuf> {
        Ok(launch_path("HISTORYROOT")?.unwrap_or_else(|| {
            self.repo.join(if standalone {
                "run/activity-history"
            } else {
                "run/native-gui/history"
            })
        }))
    }
    fn prepare(&self, kind: ReportKind, cx: &App) -> Result<(std::process::Command, PathBuf)> {
        if matches!(kind, ReportKind::BuildTools | ReportKind::BuildSolver) {
            ensure!(self.service.is_none(), "请先正常停服再构建");
            let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(path_text(&self.repo.join("scripts/gpui-maintenance.ps1")))
                .args([
                    "-Kind",
                    if matches!(kind, ReportKind::BuildTools) {
                        "tools"
                    } else {
                        "solver"
                    },
                ]);
            let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
            backend::scratch_environment(&mut cmd, &scratch);
            return Ok((cmd, backend::report_dir(&self.repo, "build")?));
        }
        let (mut cmd, stem) = match kind {
            ReportKind::Inspection
            | ReportKind::RoomList
            | ReportKind::BackupPreview
            | ReportKind::ImportPreview
            | ReportKind::Mutation => anyhow::bail!("诊断必须指定内部操作"),
            ReportKind::Solve => (
                backend::app_command(&self.repo, "target/release/battle-solver.exe")?,
                "battle-solver",
            ),
            ReportKind::Plan => (
                backend::app_command(&self.repo, "target/debug/dtnext-base-plan.exe")?,
                "base-plan",
            ),
            ReportKind::BuildTools | ReportKind::BuildSolver => unreachable!(),
            ReportKind::AssetAudit => (
                backend::app_command(&self.repo, "target/debug/dtnext.exe")?,
                "asset-audit",
            ),
            ReportKind::History | ReportKind::HistoryCheck => (
                backend::command(&self.history_server()?, &self.repo),
                "history",
            ),
        };
        let safe_tmp = self.repo.join("tmp/temp");
        std::fs::create_dir_all(&safe_tmp)?;
        let safe_tmp = safe_tmp.canonicalize()?;
        ensure!(safe_tmp.starts_with(&self.repo), "临时目录不在本仓库中。");
        backend::scratch_environment(&mut cmd, &safe_tmp);
        match kind {
            ReportKind::Inspection
            | ReportKind::RoomList
            | ReportKind::BackupPreview
            | ReportKind::ImportPreview
            | ReportKind::Mutation => unreachable!(),
            ReportKind::Solve => {
                let release = self.release()?;
                let stage = self.value(Field::Stage, cx);
                let roster = backend::local(&self.value(Field::Roster, cx))?;
                let levels = backend::local(&self.value(Field::Levels, cx))?;
                let worker = backend::local(&self.value(Field::Worker, cx))?;
                let scratch = backend::local(&self.value(Field::Scratch, cx))?;
                let budget = self
                    .value(Field::Budget, cx)
                    .parse()
                    .context("候选上限须为 1–24 的整数")?;
                let seed = self
                    .value(Field::Seed, cx)
                    .parse()
                    .context("种子须为 32 位整数")?;
                let solve = backend::Solve {
                    stage: &stage,
                    roster: &roster,
                    levels: &levels,
                    worker: &worker,
                    scratch: &scratch,
                    goal: if self.perfect { "perfect" } else { "clear" },
                    budget,
                    seed,
                };
                let _ = backend::solve_args(release, &solve, Path::new("native"))?;
                let dir = backend::report_dir(&self.repo, stem)?;
                cmd.args(backend::solve_args(release, &solve, &dir.join("native"))?);
                backend::scratch_environment(&mut cmd, &scratch);
                return Ok((cmd, dir));
            }
            ReportKind::Plan => {
                let save = backend::local(&self.value(Field::Save, cx))?;
                ensure!(save.is_file(), "请选择存档 JSON 文件");
                cmd.arg("--save")
                    .arg(save)
                    .arg("--package")
                    .arg(&self.release()?.package);
                let plan = self.value(Field::Plan, cx);
                if !plan.is_empty() {
                    cmd.arg("--config").arg(backend::local(&plan)?);
                }
            }
            ReportKind::History => {
                cmd.arg("--package")
                    .arg(self.history_package()?)
                    .args(["--history-list", "--history-list-json"]);
            }
            ReportKind::BuildTools | ReportKind::BuildSolver => unreachable!(),
            ReportKind::AssetAudit => {
                let release = self.release()?;
                let dir = backend::report_dir(&self.repo, stem)?;
                let release_root = release
                    .package
                    .ancestors()
                    .nth(4)
                    .context("资源发布目录层级不完整")?;
                let config = dir.join("audit.toml");
                std::fs::write(
                    &config,
                    format!(
                        "[resource_update]\nroot = {}\nrequired = true\non_start = false\n\n[asset_distribution]\nmode = \"current\"\nplatform = \"windows\"\nregion = \"cn\"\n",
                        serde_json::to_string(&path_text(release_root))?
                    ),
                )?;
                cmd.arg("--config").arg(path_text(&config)).args([
                    "--resource-release",
                    &release.id,
                    "--check-asset-distribution",
                    "--asset-conflicts",
                ]);
                let profile = self.value(Field::AssetProfile, cx);
                if !profile.is_empty() {
                    let profile = backend::local(&profile)?;
                    ensure!(profile.is_file(), "请选择已有的分发 TOML");
                    cmd.arg("--asset-profile").arg(path_text(&profile));
                }
                return Ok((cmd, dir));
            }
            ReportKind::HistoryCheck => {
                let activity = self.value(Field::HistoryActivity, cx);
                let slot = self.value(Field::HistorySlot, cx);
                let day = self.value(Field::HistoryDay, cx);
                ensure!(
                    history_key(&activity) && history_key(&slot),
                    "活动 ID 和槽名只能包含字母、数字、下划线和连字符（1–96 字符）"
                );
                ensure!(
                    day.is_empty() || !self.history_rewards,
                    "指定日期与领奖期不能同时使用"
                );
                let saves = self.history_root(self.history_standalone)?;
                let archive = launch_path("ASSETROOT")?
                    .unwrap_or_else(|| self.repo.join("data/resource-cache/resource-history"));
                cmd.arg("--package")
                    .arg(path_text(&self.history_package()?))
                    .args([
                        "--history-activity",
                        &activity,
                        "--history-slot",
                        &slot,
                        "--history-assets",
                        "windows",
                        "--history-check",
                        "--history-cache-only",
                    ])
                    .arg("--history-root")
                    .arg(path_text(&saves))
                    .arg("--history-asset-root")
                    .arg(path_text(&archive));
                if self.history_rewards {
                    cmd.arg("--history-rewards");
                } else if !day.is_empty() {
                    let day: u32 = day.parse().context("活动日须为 1–366 的整数")?;
                    ensure!((1..=366).contains(&day), "活动日须为 1–366 的整数");
                    cmd.arg("--history-day").arg(day.to_string());
                }
            }
        }
        Ok((cmd, backend::report_dir(&self.repo, stem)?))
    }

    fn run(&mut self, kind: ReportKind, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let (cmd, dir) = match self.prepare(kind, cx) {
            Ok(task) => task,
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
                return;
            }
        };
        if matches!(kind, ReportKind::HistoryCheck) {
            self.history_launch = self.history_package().ok().map(|p| HistoryLaunch {
                release: path_text(&p),
                activity: self.value(Field::HistoryActivity, cx),
                slot: self.value(Field::HistorySlot, cx),
                day: self.value(Field::HistoryDay, cx),
                rewards: self.history_rewards,
                standalone: self.history_standalone,
                verified: None,
            });
        }
        self.start_command(cmd, dir, kind, cx);
    }
    fn start_command(
        &mut self,
        cmd: std::process::Command,
        dir: PathBuf,
        kind: ReportKind,
        cx: &mut Context<Self>,
    ) {
        let path = dir.join(
            if matches!(kind, ReportKind::BuildTools | ReportKind::BuildSolver) {
                "build.stdout.log"
            } else {
                "report.json"
            },
        );
        let job = backend::start(cmd, path.clone());
        self.output_dir = Some(dir);
        self.running = Some(Running { job, path, kind });
        self.report.clear();
        self.status = "正在运行。可以切换页面；任务继续执行。".into();
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(150)).await;
                let Ok(busy) = this.update(cx, |this, cx| this.poll(cx)) else {
                    break;
                };
                if !busy {
                    break;
                }
            }
        })
        .detach();
    }
    fn inspect(&mut self, kind: &'static str, key: Option<String>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let result = (|| -> Result<_> {
            let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(path_text(&self.repo.join("scripts/gpui-desktop-read.ps1")))
                .args(["-Kind", kind]);
            if let Some(key) = key {
                if !history_key(&key) {
                    anyhow::bail!("请输入有效的房间号或 UID");
                }
                cmd.args(["-Key", &key]);
            }
            if kind == "client" {
                let path = self.value(Field::GameDir, cx);
                if !path.is_empty() {
                    cmd.arg("-GameDir").arg(path_text(&backend::local(&path)?));
                }
            } else {
                let service = self
                    .service
                    .as_ref()
                    .filter(|s| !s.stopping)
                    .context("请先启动本窗口的本机服务")?;
                cmd.arg("-ServiceId")
                    .arg(service.id().to_string())
                    .arg("-ManagePort")
                    .arg(service.manage_port.to_string())
                    .arg("-ServiceWork")
                    .arg(path_text(&service.work));
            }
            let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
            backend::scratch_environment(&mut cmd, &scratch);
            Ok((cmd, backend::report_dir(&self.repo, "inspect")?))
        })();
        match result {
            Ok((cmd, dir)) => {
                let report = if kind == "stronghold" {
                    self.room_cursor = None;
                    ReportKind::RoomList
                } else {
                    ReportKind::Inspection
                };
                self.start_command(cmd, dir, report, cx);
            }
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn backup_command(
        &self,
        kind: &str,
        uid: &str,
        id: &str,
        guard: Option<&str>,
    ) -> Result<(std::process::Command, PathBuf)> {
        ensure!(uid.len() <= 64 && history_key(uid), "请输入有效的目标 UID");
        let service = self
            .service
            .as_ref()
            .filter(|s| !s.stopping)
            .context("请先启动本窗口的本机服务")?;
        ensure!(
            kind == "backups" || service.writable,
            "该服务为只读，请停服后显式启用存档管理"
        );
        let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
        cmd.args(["-NoLogo", "-NoProfile", "-File"])
            .arg(path_text(&self.repo.join("scripts/gpui-desktop-read.ps1")))
            .args([
                "-Kind",
                kind,
                "-Key",
                uid,
                "-ServiceId",
                &service.id().to_string(),
                "-ManagePort",
                &service.manage_port.to_string(),
                "-ServiceWork",
            ])
            .arg(path_text(&service.work));
        if !id.is_empty() {
            cmd.args(["-BackupId", id]);
        }
        if let Some(guard) = guard {
            ensure!(hex_token(guard, 64), "恢复预览无效");
            cmd.args(["-Guard", guard]);
        }
        let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
        backend::scratch_environment(&mut cmd, &scratch);
        Ok((cmd, backend::report_dir(&self.repo, "backups")?))
    }

    fn preview_backup(&mut self, action: Option<BackupAction>, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.backup_plan = None;
        self.import_plan = None;
        let uid = self.value(Field::PlayerUid, cx);
        let id = if matches!(action, Some(BackupAction::Restore | BackupAction::Delete)) {
            self.value(Field::BackupId, cx)
        } else {
            String::new()
        };
        let result = (|| -> Result<_> {
            if matches!(action, Some(BackupAction::Restore | BackupAction::Delete)) {
                ensure!(hex_token(&id, 32), "请输入备份列表里的 32 位备份 ID");
            }
            let owner = self
                .service
                .as_ref()
                .filter(|s| !s.stopping)
                .context("请先启动本窗口的本机服务")?;
            ensure!(action.is_none() || owner.writable, "该服务为只读");
            let kind = if action == Some(BackupAction::Restore) {
                "backup-preview"
            } else {
                "backups"
            };
            let task = self.backup_command(kind, &uid, &id, None)?;
            let plan = action.map(|action| BackupPlan {
                action,
                owner: owner.id(),
                uid,
                id,
                guard: None,
                approved: false,
            });
            Ok((task, plan))
        })();
        match result {
            Ok(((cmd, dir), plan)) => {
                let kind = if plan.is_some() {
                    ReportKind::BackupPreview
                } else {
                    ReportKind::Inspection
                };
                self.backup_plan = plan;
                self.start_command(cmd, dir, kind, cx);
            }
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn commit_backup(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let result = (|| -> Result<_> {
            let plan = self.backup_plan.take().context("请先预览并核对备份操作")?;
            ensure!(
                plan.approved
                    && self
                        .service
                        .as_ref()
                        .is_some_and(|s| !s.stopping && s.writable && s.id() == plan.owner)
                    && self.value(Field::PlayerUid, cx) == plan.uid
                    && (plan.action == BackupAction::Create
                        || self.value(Field::BackupId, cx) == plan.id),
                "目标或服务已变化，请重新预览"
            );
            self.backup_command(
                plan.action.kind(),
                &plan.uid,
                &plan.id,
                plan.guard.as_deref(),
            )
        })();
        match result {
            Ok((cmd, dir)) => self.start_command(cmd, dir, ReportKind::Mutation, cx),
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn copy_old_profile(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() || self.service.is_some() {
            return;
        }
        let result = (|| -> Result<_> {
            let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(path_text(&self.repo.join("scripts/gpui-profile-copy.ps1")))
                .args(["-ReleaseId", &self.release()?.id]);
            if self.maxed {
                cmd.arg("-Maxed");
            }
            let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
            backend::scratch_environment(&mut cmd, &scratch);
            Ok((cmd, backend::report_dir(&self.repo, "profile-copy")?))
        })();
        match result {
            Ok((cmd, dir)) => self.start_command(cmd, dir, ReportKind::Mutation, cx),
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn enter_history(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let result = (|| -> Result<_> {
            let p = self.history_launch.take().context("请先检查该历史活动")?;
            let package = self.history_package()?;
            ensure!(
                path_text(&package) == p.release
                    && self.history_standalone == p.standalone
                    && self.history_rewards == p.rewards
                    && self.value(Field::HistoryActivity, cx) == p.activity
                    && self.value(Field::HistorySlot, cx) == p.slot
                    && self.value(Field::HistoryDay, cx) == p.day,
                "活动、日期、槽位或所选发布已变化，请重新检查"
            );
            let (time, version) = p.verified.context("历史活动未通过检查")?;
            let game = self.value(Field::GameDir, cx);
            let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(path_text(&self.repo.join("scripts/start-history.ps1")))
                .args([
                    "-EnterActivity",
                    &p.activity,
                    "-Slot",
                    &p.slot,
                    "-ExpectedResourceVersion",
                    &version,
                    "-ExpectedHistoryTime",
                    &time.to_string(),
                ])
                .arg("-Package")
                .arg(path_text(&package))
                .arg("-ServerExe")
                .arg(path_text(&self.history_server()?))
                .arg("-HistoryRoot")
                .arg(path_text(&self.history_root(p.standalone)?));
            for (key, flag) in [
                ("INSTALLSTATEPATH", "-InstallStatePath"),
                ("ASSETROOT", "-AssetRoot"),
                ("MAINWORKDIR", "-MainWorkDir"),
            ] {
                if let Some(path) = launch_path(key)? {
                    cmd.arg(flag).arg(path_text(&path));
                }
            }
            let seconds = launch_value("STARTUPTIMEOUTSECONDS");
            if !seconds.is_empty() {
                cmd.args(["-StartupTimeoutSeconds", &seconds]);
            }
            if !game.is_empty() {
                cmd.arg("-GameDir").arg(path_text(&backend::local(&game)?));
            }
            if p.rewards {
                cmd.arg("-Rewards");
            } else if !p.day.is_empty() {
                cmd.args(["-Day", &p.day]);
            }
            if self.history_starting_roster {
                cmd.arg("-UseStartingRoster");
            }
            let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
            backend::scratch_environment(&mut cmd, &scratch);
            Ok((cmd, backend::report_dir(&self.repo, "history-session")?))
        })();
        match result {
            Ok((cmd, dir)) => self.start_command(cmd, dir, ReportKind::Mutation, cx),
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn client_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let private = matches!(action, "private" | "configure-private");
        let game = self.value(Field::GameDir, cx);
        let result = (|| -> Result<_> {
            let path = (!game.is_empty())
                .then(|| backend::local(&game))
                .transpose()?;
            if private && self.service.is_none() {
                self.local_service(cx);
                if self.service.is_none() {
                    anyhow::bail!("{}", self.service_status);
                }
            }
            let mut cmd = backend::command(Path::new("pwsh.exe"), &self.repo);
            cmd.args(["-NoLogo", "-NoProfile", "-File"])
                .arg(path_text(&self.repo.join("scripts/gpui-client-action.ps1")))
                .args(["-Action", action]);
            if let Some(path) = path {
                cmd.arg("-GameDir").arg(path_text(&path));
            }
            if private {
                let s = self
                    .service
                    .as_ref()
                    .filter(|s| !s.stopping)
                    .context("服务尚未就绪")?;
                let r = self.release()?;
                cmd.args([
                    "-ServiceId",
                    &s.id().to_string(),
                    "-Port",
                    &s.game_port.to_string(),
                    "-ClientVersion",
                    &r.client,
                    "-ResourceVersion",
                    &r.assets,
                    "-ServiceWork",
                ])
                .arg(path_text(&s.work));
            }
            if matches!(action, "enable-plugin" | "disable-plugin") {
                let plugin = self.value(Field::PluginId, cx);
                ensure!(history_key(&plugin), "请输入允许切换的内置插件 ID");
                cmd.args(["-Plugin", &plugin]);
            }
            let scratch = backend::subdirs(&self.repo, &["tmp", "gpui-build"])?;
            backend::scratch_environment(&mut cmd, &scratch);
            Ok((cmd, backend::report_dir(&self.repo, "client")?))
        })();
        match result {
            Ok((cmd, dir)) => self.start_command(cmd, dir, ReportKind::Mutation, cx),
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn import_save(&mut self, commit: bool, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.backup_plan = None;
        let prior = self.import_plan.take();
        let result = (|| -> Result<_> {
            let uid = self.value(Field::PlayerUid, cx);
            let file = backend::local(&self.value(Field::ImportFile, cx))?;
            ensure!(file.is_file(), "请选择已有存档 JSON");
            let owner = self
                .service
                .as_ref()
                .filter(|s| !s.stopping && s.writable)
                .context("请先启用存档管理并启动本机服务")?
                .id();
            let plan = if commit {
                let prior = prior.context("请先预览导入")?;
                ensure!(
                    prior.owner == owner
                        && prior.uid == uid
                        && prior.file == file
                        && prior.hash.is_some(),
                    "源文件、UID 或服务已变化，请重新预览"
                );
                prior
            } else {
                ImportPlan {
                    owner,
                    uid,
                    file,
                    hash: None,
                    existed: false,
                }
            };
            let kind = if !commit {
                "import-preview"
            } else if plan.existed {
                "import-replace"
            } else {
                "import-create"
            };
            let (mut cmd, dir) = self.backup_command(kind, &plan.uid, "", None)?;
            cmd.arg("-SaveFile").arg(path_text(&plan.file));
            if let Some(hash) = &plan.hash {
                cmd.args(["-SourceHash", hash]);
            }
            Ok((cmd, dir, plan))
        })();
        match result {
            Ok((cmd, dir, plan)) => {
                if !commit {
                    self.import_plan = Some(plan);
                }
                self.start_command(
                    cmd,
                    dir,
                    if commit {
                        ReportKind::Mutation
                    } else {
                        ReportKind::ImportPreview
                    },
                    cx,
                );
            }
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(task) = self.running.as_ref() else {
            return false;
        };
        let mut final_result = None;
        let mut dirty = false;
        for _ in 0..32 {
            match task.job.rx.try_recv() {
                Ok(Event::Line(line)) => {
                    if self.report.len() >= 80 {
                        self.report.remove(0);
                    }
                    self.report.push(line);
                    dirty = true;
                }
                Ok(event) => {
                    final_result = Some(event);
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    final_result = Some(Event::Finished(Err(anyhow::anyhow!("工具任务提前退出"))));
                    break;
                }
            }
        }
        if let Some(event) = final_result {
            let task = self.running.take().expect("task was polled");
            self.status = match event {
                Event::Cancelled => "已取消，已生成的文件保留。".into(),
                Event::Finished(Err(e)) => format!("任务错误：{e:#}"),
                Event::Finished(Ok(status))
                    if matches!(task.kind, ReportKind::BuildTools | ReportKind::BuildSolver) =>
                {
                    if status.success() {
                        "离线构建完成。".into()
                    } else {
                        format!("离线构建失败：{status}，详情见工具日志。")
                    }
                }
                Event::Finished(Ok(status)) => {
                    let result = backend::read_json(&task.path, 24 * 1024 * 1024);
                    match result.and_then(|r| match task.kind {
                        ReportKind::Solve => backend::solver_result(&r),
                        ReportKind::HistoryCheck if status.success() => {
                            let mut plan =
                                self.history_launch.take().context("历史活动预览已失效")?;
                            ensure!(
                                r["activity"] == plan.activity && r["slot"] == plan.slot,
                                "预览活动或槽位不匹配"
                            );
                            let time = r["time"].as_i64().context("缺少漫游时钟")?;
                            let version =
                                r["assets"]["resVersion"].as_str().context("缺少资源版本")?;
                            ensure!(history_key(version), "漫游资源版本无效");
                            plan.verified = Some((time, version.to_owned()));
                            self.history_launch = Some(plan);
                            Ok(preview(&r, 120))
                        }
                        ReportKind::ImportPreview if status.success() => {
                            let mut plan = self.import_plan.take().context("预览状态已失效")?;
                            ensure!(
                                r["uid"] == plan.uid && r["applied"] == false,
                                "导入预览目标不匹配"
                            );
                            plan.hash = Some(
                                r["sourceHash"]
                                    .as_str()
                                    .filter(|x| hex_token(x, 64))
                                    .context("缺少源存档摘要")?
                                    .to_owned(),
                            );
                            plan.existed = r["existed"].as_bool().context("缺少目标状态")?;
                            self.import_plan = Some(plan);
                            Ok(preview(&r, 120))
                        }
                        ReportKind::BackupPreview if status.success() => {
                            let mut plan = self.backup_plan.take().context("预览状态已失效")?;
                            match plan.action {
                                BackupAction::Create => {
                                    let entries =
                                        r["entries"].as_array().context("备份清单不完整")?;
                                    ensure!(
                                        (entries.len() as u64) < r["limit"].as_u64().unwrap_or(0),
                                        "备份位已满"
                                    );
                                    let id = r["nextId"]
                                        .as_str()
                                        .filter(|id| hex_token(id, 32))
                                        .context("未生成备份 ID")?;
                                    plan.id = id.to_owned();
                                }
                                BackupAction::Restore => {
                                    ensure!(
                                        r["canRestore"] == true
                                            && r["uid"] == plan.uid
                                            && r["backup"]["id"] == plan.id,
                                        "当前档与备份相同、备份位不足或目标不匹配"
                                    );
                                    plan.guard = Some(
                                        r["guard"]
                                            .as_str()
                                            .filter(|x| hex_token(x, 64))
                                            .context("缺少恢复校验")?
                                            .to_owned(),
                                    );
                                }
                                BackupAction::Delete => {
                                    ensure!(
                                        r["entries"].as_array().is_some_and(|rows| rows
                                            .iter()
                                            .any(|b| b["id"] == plan.id)),
                                        "备份不存在"
                                    );
                                }
                            }
                            plan.approved = true;
                            self.backup_plan = Some(plan);
                            Ok(preview(&r, 120))
                        }
                        ReportKind::RoomList if status.success() => {
                            self.room_cursor = r["nextCursor"]
                                .as_str()
                                .filter(|x| x.len() <= 80 && history_key(x))
                                .map(str::to_owned);
                            Ok(preview(&r, 120))
                        }
                        ReportKind::History if status.success() => {
                            let rows = r["activities"].as_array().context("活动目录格式错误")?;
                            self.history_results = rows
                                .iter()
                                .filter_map(|row| {
                                    Some((
                                        row["id"].as_str()?.to_owned(),
                                        row["name"].as_str()?.to_owned(),
                                    ))
                                })
                                .collect();
                            Ok(vec![format!(
                                "找到 {} 个已结束活动，可按名称或 ID 筛选。",
                                self.history_results.len()
                            )])
                        }
                        _ => Ok(preview(&r, 120)),
                    }) {
                        Ok(lines) => {
                            self.report = lines;
                            if matches!(task.kind, ReportKind::Solve) {
                                "原生求解已结束。结果见下方。".into()
                            } else if status.success() {
                                "报告已生成。".into()
                            } else {
                                format!("工具退出：{status}")
                            }
                        }
                        Err(e) => format!("工具退出 {status}，未得到可读报告：{e:#}"),
                    }
                }
                Event::Line(_) => unreachable!(),
            };
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
        self.running.is_some()
    }

    fn replay(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let result = backend::local(&self.value(Field::Replay, cx))
            .and_then(|p| backend::read_json(&p, 16 * 1024 * 1024))
            .and_then(|v| {
                ensure!(v.is_object(), "请选择 Journal 或原生报告 JSON");
                Ok(backend::solver_result(&v)
                    .ok()
                    .filter(|_| v["actions"].is_array())
                    .unwrap_or_else(|| preview(&v, 180)))
            });
        match result {
            Ok(lines) => {
                self.report = lines;
                self.status = "已读取回放；没有启动 Worker。".into();
            }
            Err(e) => {
                self.report.clear();
                self.status = format!("{e:#}");
            }
        }
        cx.notify();
    }
    fn local_service(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        self.backup_plan = None;
        self.import_plan = None;
        if let Some(service) = &mut self.service {
            service.stop();
            self.service_status = "正在正常停服并保存快照…".into();
            cx.notify();
            return;
        }
        let result = (|| -> Result<_> {
            let game = self
                .value(Field::GamePort, cx)
                .parse()
                .context("游戏端口无效")?;
            let manage = self
                .value(Field::ManagePort, cx)
                .parse()
                .context("管理端口无效")?;
            let value = self.value(Field::Regulation, cx);
            let regulation = (!value.is_empty())
                .then(|| backend::local(&value))
                .transpose()?;
            service::LocalService::start(
                &self.repo,
                self.release()?,
                game,
                manage,
                self.maxed,
                regulation.as_deref(),
                self.allow_save_writes,
            )
        })();
        match result {
            Ok(service) => {
                self.service_status = format!(
                    "已启动本窗口的服务进程，连接前请查看日志。游戏端口 {}，管理端口 {}。",
                    self.value(Field::GamePort, cx),
                    self.value(Field::ManagePort, cx)
                );
                self.service = Some(service);
                let executor = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    loop {
                        executor.timer(Duration::from_millis(500)).await;
                        let Ok(active) = this.update(cx, |ui, cx| {
                            let Some(service) = &mut ui.service else {
                                return false;
                            };
                            match service.status() {
                                Ok(None) => true,
                                Ok(Some(state)) => {
                                    ui.service_status = if service.stopping && state.success() {
                                        "已停服；服务已正常退出。".into()
                                    } else {
                                        format!("服务已退出：{state}。请查看服务日志。")
                                    };
                                    ui.output_dir = service.log.parent().map(Path::to_owned);
                                    ui.service = None;
                                    ui.room_cursor = None;
                                    ui.backup_plan = None;
                                    ui.import_plan = None;
                                    cx.notify();
                                    false
                                }
                                Err(e) => {
                                    ui.service_status = format!("无法读取服务进程状态：{e}");
                                    cx.notify();
                                    false
                                }
                            }
                        }) else {
                            break;
                        };
                        if !active {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => self.service_status = format!("{e:#}"),
        }
        cx.notify();
    }
}

fn hex_token(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn history_key(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn preview(v: &serde_json::Value, count: usize) -> Vec<String> {
    serde_json::to_string_pretty(v)
        .unwrap_or_default()
        .lines()
        .take(count)
        .map(str::to_owned)
        .collect()
}
fn button(
    id: &'static str,
    title: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id).label(title).disabled(!enabled);
    if primary { button.primary() } else { button }
}
fn card(title: &'static str, note: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .bg(rgb(PANEL))
        .child(div().text_lg().child(title))
        .child(div().text_sm().text_color(rgb(MUTED)).child(note))
}
impl Desktop {
    fn row(
        &self,
        title: &'static str,
        f: Field,
        browse: Option<(&'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(105.))
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(90.))
                    .child(Input::new(self.field(f))),
            )
            .when_some(browse, |d, (id, dirs)| {
                d.child(
                    button(id, "选择…", false, true).on_click(
                        cx.listener(move |this, _, win, cx| this.choose(f, dirs, win, cx)),
                    ),
                )
            })
    }
}
impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.running.is_some();
        let picked = self.releases.get(self.selected);
        let badge = picked
            .map(|r| format!("PC {}  /  {}", r.client, r.assets))
            .unwrap_or_else(|| "未选资源发布".into());
        let main = match self.page {
            Page::Launch => card(
                "本机服务",
                "仅监听 127.0.0.1。使用独立 GPUI 存档目录，默认只读。",
            )
            .child(
                button(
                    "toggle-save-write",
                    if self.allow_save_writes {
                        "存档管理：允许写入"
                    } else {
                        "存档管理：只读（默认）"
                    },
                    false,
                    !busy && self.service.is_none(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.service.is_none() {
                        this.allow_save_writes = !this.allow_save_writes;
                        cx.notify();
                    }
                })),
            )
            .child(
                button(
                    "old-profile",
                    "复制所选版本的旧桌面存档到空档",
                    false,
                    !busy && self.service.is_none() && picked.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_old_profile(cx))),
            )
            .child(self.row("游戏端口", Field::GamePort, None, cx))
            .child(self.row("管理端口", Field::ManagePort, None, cx))
            .child(self.row(
                "卫戍规程",
                Field::Regulation,
                Some(("pick-regulation", false)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "save-mode",
                            if self.maxed {
                                "存档：满配测试"
                            } else {
                                "存档：普通"
                            },
                            false,
                            self.service.is_none(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.service.is_none() {
                                this.maxed = !this.maxed;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        button(
                            "service",
                            if self.service.is_some() {
                                "正常停服"
                            } else {
                                "启动本机服务"
                            },
                            true,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.local_service(cx))),
                    )
                    .child(
                        button("service-log", "查看日志文件", false, self.service.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(s) = &this.service {
                                    cx.reveal_path(&s.log);
                                }
                            })),
                    ),
            )
            .child(div().child(self.service_status.clone()))
            .when_some(self.service.as_ref(), |d, s| {
                d.child(div().text_color(rgb(MUTED)).child(path_text(&s.work)))
            }),
            Page::Releases => {
                let mut view = card(
                    "资源发布",
                    "按内容哈希校验发布，仅影响当前窗口，不修改全局 current.json。",
                )
                .child(self.row(
                    "发布根目录",
                    Field::ReleaseRoot,
                    Some(("pick-root", true)),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("refresh", "刷新", true, !busy)
                                .on_click(cx.listener(|this, _, _, cx| this.refresh_releases(cx))),
                        )
                        .child(button("history", "导出历史活动", false, !busy).on_click(
                            cx.listener(|this, _, _, cx| this.run(ReportKind::History, cx)),
                        )),
                );
                view = view
                    .child(self.row(
                        "分发配置",
                        Field::AssetProfile,
                        Some(("pick-distribution", false)),
                        cx,
                    ))
                    .child(
                        button(
                            "asset-audit",
                            "离线检查分发",
                            false,
                            !busy && picked.is_some(),
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.run(ReportKind::AssetAudit, cx)),
                        ),
                    );
                for (i, r) in self.releases.iter().enumerate() {
                    view = view.child(
                        div()
                            .id(("release", i))
                            .p_3()
                            .rounded_md()
                            .bg(rgb(if i == self.selected { BLUE } else { SURFACE }))
                            .cursor_pointer()
                            .child(format!(
                                "PC {}   ·   {}   ·   {}",
                                r.client,
                                r.assets,
                                &r.id[..8]
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.running.is_none() && this.service.is_none() {
                                    if this.selected != i {
                                        this.history_results.clear();
                                    }
                                    this.selected = i;
                                    cx.notify();
                                }
                            })),
                    );
                }
                view
            }
            Page::Solve => card(
                "原生战斗求解",
                "只用同版本原版 Worker 验证；不启动游戏、不修改存档。",
            )
            .child(self.row("关卡编号", Field::Stage, None, cx))
            .child(self.row(
                "存档 / 名单",
                Field::Roster,
                Some(("pick-roster", false)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(self.row(
                        "LevelData",
                        Field::Levels,
                        Some(("pick-levels", true)),
                        cx,
                    )))
                    .child(button("pick-map", "JSON…", false, true).on_click(
                        cx.listener(|this, _, win, cx| this.choose(Field::Levels, false, win, cx)),
                    )),
            )
            .child(self.row(
                "原生 Worker",
                Field::Worker,
                Some(("pick-worker", true)),
                cx,
            ))
            .child(self.row("临时目录", Field::Scratch, Some(("pick-scratch", true)), cx))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .child(
                        div()
                            .flex_1()
                            .child(self.row("候选上限", Field::Budget, None, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(self.row("随机种子", Field::Seed, None, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button(
                            "goal",
                            if self.perfect {
                                "目标：满血三星零漏怪"
                            } else {
                                "目标：任意通关"
                            },
                            false,
                            !busy,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.running.is_none() {
                                this.perfect = !this.perfect;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        button("solve", "开始求解", true, !busy).on_click(
                            cx.listener(|this, _, _, cx| this.run(ReportKind::Solve, cx)),
                        ),
                    ),
            ),
            Page::History => {
                let mut view = card("历史活动", "从所选发布读取目录。离线检查只读取现有槽和已缓存的清单，不下载资源、不启动游戏。")
                    .child(self.row("名称或 ID", Field::HistorySearch, None, cx))
                    .child(div().flex().gap_2()
                        .child(button("history-load", "加载目录", true, !busy && self.history_package().is_ok())
                            .on_click(cx.listener(|this, _, _, cx| this.run(ReportKind::History, cx))))
                        .child(button("history-filter", "筛选", false, !self.history_results.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.history_filter = this.value(Field::HistorySearch, cx).to_lowercase();
                                cx.notify();
                            }))))
                    .child(self.row("活动 ID", Field::HistoryActivity, None, cx))
                    .child(self.row("存档槽", Field::HistorySlot, None, cx))
                    .child(self.row("活动日", Field::HistoryDay, None, cx))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button("history-root", if self.history_standalone { "存档：独立历史入口" } else { "存档：旧桌面入口" }, false, !busy)
                            .on_click(cx.listener(|this, _, _, cx| { this.history_standalone = !this.history_standalone; cx.notify(); })))
                        .child(button("history-phase", if self.history_rewards { "时段：领奖期" } else { "时段：活动进行期" }, false, !busy)
                            .on_click(cx.listener(|this, _, _, cx| { this.history_rewards = !this.history_rewards; cx.notify(); })))
                        .child(button("history-check", "检查所选活动", true, !busy && self.history_package().is_ok())
                            .on_click(cx.listener(|this, _, _, cx| this.run(ReportKind::HistoryCheck, cx)))))
                    .child(self.row("游戏安装目录", Field::GameDir, Some(("pick-history-game", true)), cx))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button("history-roster", if self.history_starting_roster { "新槽：初始阵容" } else { "新槽：沿用主档阵容" }, false, !busy)
                            .on_click(cx.listener(|this, _, _, cx| { this.history_starting_roster = !this.history_starting_roster; cx.notify(); })))
                        .child(button("history-enter", "进入已检查的历史活动", true,
                                !busy && self.history_launch.as_ref().is_some_and(|p| p.verified.is_some()))
                            .on_click(cx.listener(|this, _, _, cx| this.enter_history(cx)))));
                let matching = self.history_results.iter().filter(|(id, name)| {
                    id.to_lowercase().contains(&self.history_filter)
                        || name.to_lowercase().contains(&self.history_filter)
                });
                if !self.history_results.is_empty() {
                    view = view.child(format!(
                        "匹配 {} 项，最多显示前 20 项。",
                        matching.clone().count()
                    ));
                }
                for (i, (id, name)) in matching.take(20).enumerate() {
                    let chosen = id.clone();
                    view = view.child(
                        div()
                            .id(("history-result", i))
                            .p_2()
                            .rounded_md()
                            .bg(rgb(SURFACE))
                            .cursor_pointer()
                            .child(format!("{name} · {id}"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.running.is_none() {
                                    this.history_activity.update(cx, |input, cx| {
                                        input.set_value(chosen.clone(), window, cx)
                                    });
                                    cx.notify();
                                }
                            })),
                    );
                }
                view
            }
            Page::Replay => card(
                "战斗回放检查",
                "读取已经生成的 Journal 或原生结果，不重放、不提交结算。",
            )
            .child(self.row("JSON 文件", Field::Replay, Some(("pick-replay", false)), cx))
            .child(
                button("replay", "读取并分析", true, !busy)
                    .on_click(cx.listener(|this, _, _, cx| this.replay(cx))),
            ),
            Page::Planner => card("离线基建规划", "用所选发布和存档快照规划，不写回存档。")
                .child(self.row("存档快照", Field::Save, Some(("pick-save", false)), cx))
                .child(self.row("可选配置", Field::Plan, Some(("pick-plan", false)), cx))
                .child(
                    button("plan", "运行规划", true, !busy)
                        .on_click(cx.listener(|this, _, _, cx| this.run(ReportKind::Plan, cx))),
                ),
            Page::Inspection => {
                let can_query = !busy && self.service.as_ref().is_some_and(|s| !s.stopping);
                let reads = [
                    ("overview", "服务概览"),
                    ("shards", "分片"),
                    ("config", "脱敏配置"),
                    ("activities", "活动"),
                    ("pools", "寻访"),
                    ("items", "物品"),
                    ("capture", "抓包摘要"),
                    ("players", "玩家列表"),
                ];
                card(
                    "只读诊断",
                    "客户端桥和插件清单不会改文件。服务查询仅限本窗口启动的实例。",
                )
                .child(self.row("游戏目录", Field::GameDir, Some(("pick-game", true)), cx))
                .child(
                    button("client-read", "检测客户端／桥／配置", true, !busy)
                        .on_click(cx.listener(|this, _, _, cx| this.inspect("client", None, cx))),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .children(reads.into_iter().map(|(key, title)| {
                            button(key, title, false, can_query).on_click(
                                cx.listener(move |this, _, _, cx| this.inspect(key, None, cx)),
                            )
                        })),
                )
                .child(self.row("玩家 UID", Field::PlayerUid, None, cx))
                .child(
                    button("player-detail", "按 UID 查玩家", false, can_query).on_click(
                        cx.listener(|this, _, _, cx| {
                            let uid = this.value(Field::PlayerUid, cx);
                            this.inspect("player", Some(uid), cx);
                        }),
                    ),
                )
                .child(self.row("卫戍查询", Field::RoomKey, None, cx))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("stronghold-first", "卫戍房间列表", false, can_query).on_click(
                                cx.listener(|this, _, _, cx| this.inspect("stronghold", None, cx)),
                            ),
                        )
                        .child(
                            button(
                                "stronghold-next",
                                "下一页",
                                false,
                                can_query && self.room_cursor.is_some(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cursor = this.room_cursor.clone();
                                if cursor.is_some() {
                                    this.inspect("stronghold", cursor, cx);
                                }
                            })),
                        )
                        .child(
                            button("stronghold-room", "按房间号查详情", false, can_query).on_click(
                                cx.listener(|this, _, _, cx| {
                                    let key = this.value(Field::RoomKey, cx);
                                    this.inspect("stronghold-room", Some(key), cx);
                                }),
                            ),
                        )
                        .child(
                            button("stronghold-player", "按 UID 查所在房间", false, can_query)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let key = this.value(Field::RoomKey, cx);
                                    this.inspect("stronghold-player", Some(key), cx);
                                })),
                        ),
                )
            }
            Page::Maintenance => card(
                "项目维护",
                "只从本地缓存构建，不启动或部署服务。日志保存在本次报告目录。",
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "build-tools",
                            "构建服务与基建规划器",
                            true,
                            !busy && self.service.is_none(),
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.run(ReportKind::BuildTools, cx)),
                        ),
                    )
                    .child(
                        button(
                            "build-solver",
                            "构建战斗求解器",
                            false,
                            !busy && self.service.is_none(),
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| this.run(ReportKind::BuildSolver, cx)),
                        ),
                    )
                    .child(button("reveal-lua", "插件源码目录", false, true).on_click(
                        cx.listener(|this, _, _, cx| {
                            cx.reveal_path(&this.repo.join("tools/il2cpp-bridge/lua"))
                        }),
                    )),
            )
            .child(self.row(
                "游戏目录",
                Field::GameDir,
                Some(("pick-maint-game", true)),
                cx,
            ))
            .child(
                button("reveal-game", "打开所选游戏目录", false, true).on_click(cx.listener(
                    |this, _, _, cx| {
                        match backend::local(&this.value(Field::GameDir, cx)) {
                            Ok(path) if path.is_dir() => cx.reveal_path(&path),
                            _ => this.status = "请选择已存在的非 C 盘游戏目录。".into(),
                        }
                        cx.notify();
                    },
                )),
            ),
            Page::Backups => {
                let ready = !busy && self.service.as_ref().is_some_and(|s| !s.stopping);
                let writable = ready && self.service.as_ref().is_some_and(|s| s.writable);
                let pending = self.backup_plan.as_ref().filter(|p| p.approved);
                let import = self.import_plan.as_ref().filter(|p| p.hash.is_some());
                let import_review = import
                    .map(|p| {
                        format!(
                            "UID {}：{} · {}",
                            p.uid,
                            if p.existed {
                                "先备份，再覆盖存档"
                            } else {
                                "创建新存档"
                            },
                            p.file.file_name().unwrap_or_default().to_string_lossy()
                        )
                    })
                    .unwrap_or_else(|| "导入时请选择已有 JSON，预览后再确认。".into());
                let review = pending
                    .map(|p| format!("确认 UID {} · {} · {}", p.uid, p.action.label(), p.id))
                    .unwrap_or_else(|| "先预览，再确认；恢复前会保留救援备份。".into());
                card(
                    "存档备份",
                    "仅作用于此窗口启动的本机服务。写入需在启动前显式开启；导入和恢复前须退出游戏。",
                )
                .child(self.row("玩家 UID", Field::PlayerUid, None, cx))
                .child(self.row("备份 ID", Field::BackupId, None, cx))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("backup-list", "列出备份", true, ready).on_click(
                                cx.listener(|this, _, _, cx| this.preview_backup(None, cx)),
                            ),
                        )
                        .children(
                            [
                                ("backup-new", "预览创建", BackupAction::Create),
                                ("backup-recover", "预览恢复", BackupAction::Restore),
                                ("backup-delete", "预览删除", BackupAction::Delete),
                            ]
                            .into_iter()
                            .map(|(key, label, action)| {
                                button(key, label, false, writable).on_click(cx.listener(
                                    move |this, _, _, cx| this.preview_backup(Some(action), cx),
                                ))
                            }),
                        ),
                )
                .child(div().text_color(rgb(MUTED)).child(review))
                .child(
                    button(
                        "backup-confirm",
                        "确认执行上述备份操作",
                        true,
                        writable && pending.is_some(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.commit_backup(cx))),
                )
                .child(self.row("导入源文件", Field::ImportFile, Some(("pick-import", false)), cx))
                .child(div().text_color(rgb(MUTED)).child(import_review))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("save-import-preview", "预览导入 JSON", false, writable)
                        .on_click(cx.listener(|this, _, _, cx| this.import_save(false, cx))))
                    .child(button("save-import-commit", "确认按预览导入", true, writable && import.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.import_save(true, cx)))))
            }
            Page::Client => card(
                "客户端",
                "只切换已有配置，不替换 DLL。私服模式要求签名与版本校验；请先正常退出游戏。",
            )
            .child(self.row(
                "游戏安装目录",
                Field::GameDir,
                Some(("pick-client-dir", true)),
                cx,
            ))
            .child(
                button("client-detect", "检测客户端、桥和插件", false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| this.inspect("client", None, cx))),
            )
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        ("client-start-private", "启动私服客户端", "private", true),
                        (
                            "client-config-private",
                            "只配置私服",
                            "configure-private",
                            true,
                        ),
                        ("client-start-official", "启动官服客户端", "official", false),
                        (
                            "client-config-official",
                            "只切回官服",
                            "configure-official",
                            false,
                        ),
                    ]
                    .into_iter()
                    .map(|(id, label, action, needs_release)| {
                        button(
                            id,
                            label,
                            false,
                            !busy && (!needs_release || picked.is_some()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.client_action(action, cx)))
                    }),
                ),
            )
            .child(self.row("内置插件 ID", Field::PluginId, None, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("client-enable-plugin", "启用内置插件", false, !busy).on_click(
                            cx.listener(|this, _, _, cx| this.client_action("enable-plugin", cx)),
                        ),
                    )
                    .child(
                        button("client-disable-plugin", "停用内置插件", false, !busy).on_click(
                            cx.listener(|this, _, _, cx| this.client_action("disable-plugin", cx)),
                        ),
                    ),
            ),
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .w(px(210.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .bg(rgb(PANEL))
                    .child(div().text_xl().child("DoctorateNext"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .mb_4()
                            .child("GPUI 桌面控制台"),
                    )
                    .children(NAV.into_iter().enumerate().map(|(i, (page, title))| {
                        div()
                            .id(("navigation", i))
                            .p_3()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(rgb(if page == self.page { SURFACE } else { PANEL }))
                            .child(title)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.page = page;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("main")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .overflow_y_scroll()
                    .p_5()
                    .gap_3()
                    .child(div().text_sm().text_color(rgb(MUTED)).child(badge))
                    .child(main)
                    .child(
                        card("任务状态", "后台执行；原生通关与预算内未找到分别显示。")
                            .child(div().child(self.status.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button(
                                            "cancel",
                                            "取消本次任务",
                                            false,
                                            self.running.as_ref().is_some_and(|r| {
                                                !matches!(r.kind, ReportKind::Mutation)
                                            }),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(task) =
                                                    this.running.as_ref().filter(|r| {
                                                        !matches!(r.kind, ReportKind::Mutation)
                                                    })
                                                {
                                                    task.job.cancel.store(true, Ordering::Relaxed);
                                                    this.status = "正在取消…".into();
                                                    cx.notify();
                                                }
                                            }),
                                        ),
                                    )
                                    .child(
                                        button(
                                            "report-folder",
                                            "打开报告目录",
                                            false,
                                            self.output_dir.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_report(cx)),
                                        ),
                                    ),
                            )
                            .children(
                                self.report
                                    .iter()
                                    .cloned()
                                    .map(|line| div().text_sm().text_color(rgb(MUTED)).child(line)),
                            ),
                    ),
            )
    }
}

fn find_repo() -> Result<PathBuf> {
    let here = std::env::current_dir()?;
    let dir = here
        .ancestors()
        .find(|p| p.join("start-gui.cmd").is_file())
        .context("请从 DoctorateNext 仓库启动")?;
    backend::local(&path_text(dir))
}

struct Smoke {
    history: bool,
    assets: bool,
    resource_root: String,
    stage: String,
    roster: String,
    levels: String,
    worker: String,
    scratch: String,
}
impl Smoke {
    fn parse() -> Result<Option<Self>> {
        let mut args = std::env::args().skip(1);
        let Some(flag) = args.next() else {
            return Ok(None);
        };
        if flag == "--history" {
            ensure!(args.next().is_none(), "历史入口不接受额外参数");
            return Ok(None);
        }
        let history = flag == "--smoke-history";
        let assets = flag == "--smoke-assets";
        ensure!(
            history || assets || flag == "--smoke-solve",
            "未知启动选项：{flag}"
        );
        let mut next = || {
            args.next()
                .context("需要资源根目录、关卡、存档、地图、Worker 和临时目录")
        };
        let result = Self {
            history,
            assets,
            resource_root: next()?,
            stage: if assets {
                next().unwrap_or_default()
            } else {
                next()?
            },
            roster: if history || assets {
                String::new()
            } else {
                next()?
            },
            levels: if history || assets {
                String::new()
            } else {
                next()?
            },
            worker: if history || assets {
                String::new()
            } else {
                next()?
            },
            scratch: if history || assets {
                String::new()
            } else {
                next()?
            },
        };
        ensure!(args.next().is_none(), "冒烟验证参数过多");
        Ok(Some(result))
    }
    fn start(self, window: &mut Window, desktop: &Entity<Desktop>, cx: &mut App) {
        desktop.update(cx, |ui, cx| {
            if self.assets {
                ui.release_root.update(cx, |input, cx| {
                    input.set_value(self.resource_root, window, cx)
                });
                ui.asset_profile
                    .update(cx, |input, cx| input.set_value(self.stage, window, cx));
                ui.page = Page::Releases;
                ui.refresh_releases(cx);
                ui.run(ReportKind::AssetAudit, cx);
                return;
            }
            if self.history {
                ui.release_root.update(cx, |input, cx| {
                    input.set_value(self.resource_root, window, cx)
                });
                ui.history_activity
                    .update(cx, |input, cx| input.set_value(self.stage, window, cx));
                ui.page = Page::History;
                ui.refresh_releases(cx);
                ui.run(ReportKind::HistoryCheck, cx);
                return;
            }
            for (field, value) in [
                (Field::ReleaseRoot, self.resource_root),
                (Field::Stage, self.stage),
                (Field::Roster, self.roster),
                (Field::Levels, self.levels),
                (Field::Worker, self.worker),
                (Field::Scratch, self.scratch),
                (Field::Budget, "1".into()),
            ] {
                ui.field(field)
                    .update(cx, |input, cx| input.set_value(value, window, cx));
            }
            ui.page = Page::Solve;
            ui.refresh_releases(cx);
            ui.run(ReportKind::Solve, cx);
        });
    }
}

fn main() -> Result<()> {
    let repo = find_repo()?;
    let smoke = Smoke::parse()?;
    let history_entry = std::env::args()
        .nth(1)
        .is_some_and(|arg| arg == "--history");
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result_flag = failed.clone();
    Application::new().run(move |cx: &mut App| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(800.)), cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let testing = smoke.is_some();
        let success_flag = result_flag.clone();
        let result = cx.open_window(
            WindowOptions {
                show: !testing,
                window_min_size: Some(size(px(820.), px(580.))),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("DoctorateNext · GPUI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let desktop = cx.new(|cx| {
                    let mut ui = Desktop::new(repo, window, cx);
                    if history_entry {
                        ui.page = Page::History;
                        ui.history_standalone = true;
                    }
                    ui
                });
                if !testing {
                    let weak = desktop.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        weak.update(cx, |ui, cx| {
                            if let Some(task) = &ui.running {
                                if matches!(task.kind, ReportKind::Mutation) {
                                    ui.status = "正在等待写操作回执；请等结果返回再关闭。".into();
                                } else {
                                    task.job.cancel.store(true, Ordering::Relaxed);
                                    ui.status = "正在停止任务。结束后再关闭窗口。".into();
                                }
                                cx.notify();
                                return false;
                            }
                            if let Some(service) = &mut ui.service {
                                service.stop();
                                ui.service_status = "正在保存快照。服务退出后再关闭窗口。".into();
                                cx.notify();
                                return false;
                            }
                            true
                        })
                        .unwrap_or(true)
                    });
                }
                if let Some(smoke) = smoke {
                    let history = smoke.history;
                    let assets = smoke.assets;
                    smoke.start(window, &desktop, cx);
                    let last = desktop.downgrade();
                    let timer = cx.background_executor().clone();
                    cx.spawn(async move |cx| {
                        let now = std::time::Instant::now();
                        loop {
                            timer.timer(Duration::from_millis(150)).await;
                            let Ok(state) = last.update(cx, |ui, _| {
                                if let Some(task) = &ui.running {
                                    if now.elapsed() > Duration::from_secs(180) {
                                        task.job.cancel.store(true, Ordering::Relaxed);
                                    }
                                    return None;
                                }
                                let ok = if assets {
                                    ui.status == "报告已生成。"
                                        && ui.report.iter().any(|s| s.contains("\"resVersion\""))
                                } else if history {
                                    ui.status == "报告已生成。"
                                        && ui.report.iter().any(|s| s.contains("\"resVersion\""))
                                } else {
                                    ui.report
                                        .first()
                                        .is_some_and(|s| s.contains("原生独立回放已达标"))
                                };
                                Some((ok, ui.output_dir.clone(), ui.status.clone()))
                            }) else {
                                break;
                            };
                            if let Some((ok, dir, status)) = state {
                                success_flag.store(!ok, Ordering::Relaxed);
                                if ok {
                                    println!(
                                        "PASS: GPUI {} / {}",
                                        if assets {
                                            "offline distribution audit"
                                        } else if history {
                                            "offline history"
                                        } else {
                                            "native solver"
                                        },
                                        dir.expect("report directory").display()
                                    );
                                } else {
                                    eprintln!("GPUI native smoke: {status} ({dir:?})");
                                }
                                let _ = cx.update(|cx| cx.quit());
                                break;
                            }
                        }
                    })
                    .detach();
                }
                cx.new(|cx| Root::new(desktop, window, cx))
            },
        );
        if let Err(e) = result {
            result_flag.store(true, Ordering::Relaxed);
            eprintln!("打开 GPUI 控制台失败：{e:#}");
            cx.quit();
        } else if !testing {
            cx.activate(true);
        }
    });
    ensure!(!failed.load(Ordering::Relaxed), "GPUI 启动或冒烟验证失败");
    Ok(())
}
