mod view;

use crate::{
    Desktop, Field, Page, backend,
    commands::Tool,
    history_key, input, launch_path, launch_value, path_text,
    reports::{Report, preview},
    tasks::TaskCommand,
};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Datelike, FixedOffset};
use gpui::{App, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};
use serde::Deserialize;
use serde_json::Value;
use std::{path::PathBuf, process::Command};

pub(crate) struct HistoryPage {
    catalog: Option<Vec<Activity>>,
    catalog_requested: bool,
    home_catalog_for: Option<PathBuf>,
    page: usize,
    category: Option<Category>,
    edition: Option<bool>,
    year: Option<i32>,
    selected: Option<usize>,
    pub search: Entity<InputState>,
    pub slot: Entity<InputState>,
    pub day: Entity<InputState>,
    phase: Phase,
    advanced: bool,
    pub standalone: bool,
    pub starting_roster: bool,
    launch: Option<HistoryLaunch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    id: String,
    name: String,
    #[serde(default)]
    kind: String,
    is_replicate: Option<bool>,
    start: i64,
    end: i64,
    reward_end: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    SideStory,
    MiniStory,
    MainStory,
    Rewards,
    CoOp,
    Challenge,
    GameMode,
    Other,
}

impl Category {
    const ALL: [Self; 8] = [
        Self::SideStory,
        Self::MiniStory,
        Self::MainStory,
        Self::Rewards,
        Self::CoOp,
        Self::Challenge,
        Self::GameMode,
        Self::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::SideStory => "Side Story",
            Self::MiniStory => "故事集",
            Self::MainStory => "主线",
            Self::Rewards => "签到与福利",
            Self::CoOp => "联机",
            Self::Challenge => "挑战",
            Self::GameMode => "主题玩法",
            Self::Other => "其他",
        }
    }

    fn classify(kind: &str, id: &str) -> Self {
        match kind {
            "TYPE_ACT3D0" | "TYPE_ACT5D0" | "TYPE_ACT9D0" => Self::SideStory,
            kind if kind.starts_with("TYPE_ACT") && kind.ends_with("SIDE") => Self::SideStory,
            "MINISTORY" | "TYPE_ACT4D0" => Self::MiniStory,
            "TYPE_MAINSS" | "MAIN_BUFF" | "MAINLINE_BP" => Self::MainStory,
            "LOGIN_ONLY" | "PRAY_ONLY" | "BLESS_ONLY" | "FLIP_ONLY" | "RECRUIT_ONLY"
            | "GRID_GACHA" | "GRID_GACHA_V2" => Self::Rewards,
            kind if kind.starts_with("CHECKIN_") => Self::Rewards,
            "TEAM_QUEST" | "ENEMY_DUEL" => Self::CoOp,
            kind if kind == "MULTIPLAY" || kind.starts_with("MULTIPLAY_") => Self::CoOp,
            "TYPE_ACT5D1" | "TYPE_ACT42D0" | "BOSS_RUSH" | "VEC_BREAK" | "VEC_BREAK_V2"
            | "INTERLOCK" => Self::Challenge,
            "ROGUELIKE" | "AUTOCHESS_VERIFY1" | "HALFIDLE_VERIFY1" | "ARCADE" | "ARK_HUB"
            | "ACT_FOOTBALL" => Self::GameMode,
            // Older schemas lack an enum entry for these verified catalog rows.
            "" | "ENUM" => match id {
                "1stact" | "act54side" | "act55side" => Self::SideStory,
                "act1reward" => Self::Rewards,
                "act38d1" => Self::Challenge,
                "act1autochess" | "act2autochess" | "act1sandbox" => Self::GameMode,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }
}

fn beijing_time(seconds: i64) -> Option<DateTime<FixedOffset>> {
    let zone = FixedOffset::east_opt(8 * 3600).expect("UTC+8");
    DateTime::from_timestamp(seconds, 0).map(|time| time.with_timezone(&zone))
}

impl Activity {
    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    fn search_label(&self) -> String {
        format!("{} · {} · {}", self.name(), self.category().label(), self.id)
    }

    fn start_year(&self) -> Option<i32> {
        beijing_time(self.start).map(|time| time.year())
    }

    fn matches_filters(&self, query: &str, category: Option<Category>, edition: Option<bool>, year: Option<i32>) -> bool {
        category.is_none_or(|value| self.category() == value)
            && year.is_none_or(|value| self.start_year() == Some(value))
            // Older activity tables may not specify an edition. Unknown is not original.
            && edition.is_none_or(|value| self.is_replicate == Some(value))
            && (query.trim().is_empty()
                || crate::search_select::matches(query, &self.id, &self.search_label()))
    }

    fn category(&self) -> Category {
        Category::classify(&self.kind, &self.id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Resume,
    Day,
    Rewards,
}

impl HistoryPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let page = Self {
            catalog: None,
            catalog_requested: false,
            home_catalog_for: None,
            page: 0,
            category: None,
            edition: None,
            year: None,
            selected: None,
            search: input(window, cx, "搜索活动名称或 ID", String::new()),
            slot: input(window, cx, "存档槽名", "default".into()),
            day: input(window, cx, "1–366", "1".into()),
            phase: Phase::Resume,
            advanced: false,
            standalone: false,
            starting_roster: false,
            launch: None,
        };
        cx.subscribe(&page.search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.history.page = 0;
                cx.notify();
            }
        })
        .detach();
        for field in [&page.slot, &page.day] {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        page
    }

    pub(crate) fn invalidate_catalog(&mut self) {
        self.catalog = None;
        self.catalog_requested = false;
        self.page = 0;
        self.category = None;
        self.edition = None;
        self.year = None;
        self.selected = None;
        self.launch = None;
    }

    fn matching_activities<'a>(&'a self, query: &'a str) -> impl Iterator<Item = &'a Activity> + 'a {
        self.catalog
            .iter()
            .flatten()
            .filter(move |row| row.matches_filters(query, self.category, self.edition, self.year))
    }

    pub(crate) fn search_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        use crate::search_select::Candidate;
        self.matching_activities(query)
            .take(128)
            .map(|row| Candidate::new(row.id.clone(), row.search_label()))
            .collect()
    }

    pub(crate) fn select(&mut self, id: &str) -> Result<()> {
        let index = self
            .catalog
            .as_ref()
            .and_then(|rows| rows.iter().position(|row| row.id == id))
            .with_context(|| format!("当前目录没有活动 {id}"))?;
        self.selected = Some(index);
        self.phase = Phase::Resume;
        self.advanced = false;
        self.launch = None;
        Ok(())
    }

    fn activity(&self) -> Option<&Activity> {
        self.catalog.as_ref()?.get(self.selected?)
    }
}

#[derive(PartialEq, Eq)]
pub(crate) struct HistorySelection {
    package: PathBuf,
    activity: String,
    slot: String,
    day: String,
    rewards: bool,
    standalone: bool,
}

struct HistoryLaunch {
    selection: HistorySelection,
    verified: Option<Verification>,
}

struct Verification {
    time: i64,
    saved_time: Option<i64>,
    version: String,
    content_hash: String,
    manifest_sha256: String,
}

impl Desktop {
    pub(crate) fn history_package(&self) -> Result<PathBuf> {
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
        let exe = match launch_path("SERVEREXE")? {
            Some(exe) => exe,
            None => backend::tool_binary(&self.repo, "server")?,
        };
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
    fn history_command(&self) -> Result<Command> {
        let mut cmd = backend::command(&self.history_server()?, &self.repo);
        let scratch = backend::subdirs(&self.repo, &["tmp", "temp"])?;
        backend::scratch_environment(&mut cmd, &scratch);
        Ok(cmd)
    }

    pub(crate) fn load_home_history(&mut self, cx: &mut Context<Self>) {
        let Ok(package) = self.history_package() else {
            return;
        };
        if self.history.catalog.is_some()
            || self.history.home_catalog_for.as_ref() == Some(&package)
        {
            return;
        }
        let Ok(mut command) = self.history_command() else {
            return;
        };
        self.history.home_catalog_for = Some(package.clone());
        command
            .arg("--package")
            .arg(path_text(&package))
            .args(["--history-list", "--history-list-json"]);
        let task = cx.background_executor().spawn(async move {
            let out = command.output().ok()?;
            if !out.status.success() || out.stdout.len() > 2 * 1024 * 1024 {
                return None;
            }
            let result: Value = dtnext_json::from_slice(&out.stdout).ok()?;
            serde_json::from_value::<Vec<Activity>>(result.get("activities")?.clone()).ok()
        });
        cx.spawn(async move |weak, cx| {
            if let Some(rows) = task.await {
                let _ = weak.update(cx, |ui, cx| {
                    if ui.history.catalog.is_none()
                        && ui.history_package().ok().as_ref() == Some(&package)
                    {
                        ui.history.catalog = Some(rows);
                        ui.history.catalog_requested = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn ensure_history_catalog(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::History
            && !self.tasks.busy()
            && !self.history.catalog_requested
            && self.history_package().is_ok()
        {
            self.run(Tool::History, cx);
        }
    }

    pub(crate) fn history_list_command(&mut self) -> Result<TaskCommand> {
        self.history.invalidate_catalog();
        self.history.catalog_requested = true;
        let mut cmd = self.history_command()?;
        cmd.arg("--package")
            .arg(self.history_package()?)
            .args(["--history-list", "--history-list-json"]);
        let dir = backend::report_dir(&self.repo, "history")?;
        Ok(TaskCommand::json(
            cmd,
            dir,
            Report::OnSuccess(Self::apply_history_list),
        ))
    }

    fn history_selection(&self, cx: &App) -> Result<HistorySelection> {
        Ok(HistorySelection {
            package: self.history_package()?,
            activity: self
                .history
                .activity()
                .context("请从目录选择活动期次")?
                .id
                .clone(),
            slot: self.value(Field::HistorySlot, cx),
            day: if self.history.phase == Phase::Day {
                let day: u32 = self
                    .value(Field::HistoryDay, cx)
                    .parse()
                    .context("作战日须为 1–366 的整数")?;
                ensure!((1..=366).contains(&day), "作战日须为 1–366 的整数");
                day.to_string()
            } else {
                String::new()
            },
            rewards: self.history.phase == Phase::Rewards,
            standalone: self.history.standalone,
        })
    }

    fn verified_history(&self, cx: &App) -> Result<(&HistorySelection, &Verification)> {
        let plan = self.history.launch.as_ref().context("请先检查该历史活动")?;
        ensure!(
            self.history_selection(cx)? == plan.selection,
            "活动、日期、槽位或所选发布已变化，请重新检查"
        );
        let verified = plan.verified.as_ref().context("历史活动未通过检查")?;
        Ok((&plan.selection, verified))
    }

    pub(crate) fn history_check_command(&mut self, cx: &App) -> Result<TaskCommand> {
        let mut cmd = self.history_command()?;
        let selection = self.history_selection(cx)?;
        ensure!(
            history_key(&selection.activity) && history_key(&selection.slot),
            "活动 ID 和槽名只能包含字母、数字、下划线和连字符（1–96 字符）"
        );
        let saves = self.history_root(selection.standalone)?;
        let archive = launch_path("ASSETROOT")?
            .unwrap_or_else(|| self.repo.join("data/resource-cache/resource-history"));
        cmd.arg("--package")
            .arg(path_text(&selection.package))
            .args([
                "--history-activity",
                &selection.activity,
                "--history-slot",
                &selection.slot,
                "--history-assets",
                "windows",
                "--history-check",
                "--history-cache-only",
            ])
            .arg("--history-root")
            .arg(path_text(&saves))
            .arg("--history-asset-root")
            .arg(path_text(&archive));
        if selection.rewards {
            cmd.arg("--history-rewards");
        } else if !selection.day.is_empty() {
            cmd.arg("--history-day").arg(&selection.day);
        }
        let dir = backend::report_dir(&self.repo, "history")?;
        self.history.launch = Some(HistoryLaunch {
            selection,
            verified: None,
        });
        Ok(TaskCommand::json(
            cmd,
            dir,
            Report::OnSuccess(Self::apply_history_check),
        ))
    }

    fn apply_history_check(&mut self, r: &Value) -> Result<Vec<String>> {
        let mut plan = self.history.launch.take().context("历史活动预览已失效")?;
        ensure!(
            r["activity"] == plan.selection.activity && r["slot"] == plan.selection.slot,
            "预览活动或槽位不匹配"
        );
        let time = r["time"].as_i64().context("缺少漫游时钟")?;
        let version = r["assets"]["resVersion"].as_str().context("缺少资源版本")?;
        ensure!(history_key(version), "漫游资源版本无效");
        let content_hash = r["contentHash"]
            .as_str()
            .filter(|hash| backend::hex64(hash))
            .context("缺少有效的漫游内容包摘要")?;
        let manifest_sha256 = r["assets"]["manifestSha256"]
            .as_str()
            .filter(|hash| backend::hex64(hash))
            .context("缺少有效的历史资源清单摘要")?;
        let saved_time =
            Option::<i64>::deserialize(r.get("savedTime").context("缺少存档时钟状态")?)?;
        plan.verified = Some(Verification {
            time,
            saved_time,
            version: version.to_owned(),
            content_hash: content_hash.to_owned(),
            manifest_sha256: manifest_sha256.to_owned(),
        });
        self.history.launch = Some(plan);
        Ok(preview(r, 120))
    }

    fn apply_history_list(&mut self, r: &Value) -> Result<Vec<String>> {
        let rows = Vec::<Activity>::deserialize(&r["activities"]).context("活动目录格式错误")?;
        let count = rows.len();
        self.history.catalog = Some(rows);
        Ok(vec![format!("找到 {count} 个已结束活动。")])
    }

    fn history_roster_service(&self) -> Option<&crate::service::LocalService> {
        self.service.as_ref().filter(|service| {
            !service.stopping && service.work == self.profiles.active().work_dir(&self.repo)
        })
    }

    pub(crate) fn enter_history(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<_> {
            let (p, verified) = self.verified_history(cx)?;
            let game = self.require_game_directory(cx)?;
            let mut cmd = backend::desktop_script(&self.repo, "start-history.ps1")?;
            cmd.args([
                "-DesktopLaunch",
                "-EnterActivity",
                &p.activity,
                "-Slot",
                &p.slot,
                "-ExpectedResourceVersion",
                &verified.version,
                "-ExpectedHistoryTime",
                &verified.time.to_string(),
                "-ExpectedContentHash",
                &verified.content_hash,
                "-ExpectedManifestSha256",
                &verified.manifest_sha256,
            ])
            .arg("-Package")
            .arg(path_text(&p.package))
            .arg("-ServerExe")
            .arg(path_text(&self.history_server()?))
            .arg("-HistoryRoot")
            .arg(path_text(&self.history_root(p.standalone)?));
            for (key, flag) in [
                ("INSTALLSTATEPATH", "-InstallStatePath"),
                ("ASSETROOT", "-AssetRoot"),
            ] {
                if let Some(path) = launch_path(key)? {
                    cmd.arg(flag).arg(path_text(&path));
                }
            }
            if verified.saved_time.is_none() && !self.history.starting_roster {
                if let Some(path) = launch_path("MAINWORKDIR")? {
                    cmd.arg("-MainWorkDir").arg(path_text(&path));
                } else {
                    let service = self.history_roster_service()
                        .context("请从本窗口启动所选存档的本机服务，或在存档与启动设置中选择初始干员。")?;
                    service.bind_manage_command(&mut cmd);
                }
            }
            let seconds = launch_value("STARTUPTIMEOUTSECONDS");
            if !seconds.is_empty() {
                cmd.args(["-StartupTimeoutSeconds", &seconds]);
            }
            cmd.arg("-GameDir").arg(path_text(&game));
            if p.rewards {
                cmd.arg("-Rewards");
            } else if !p.day.is_empty() {
                cmd.args(["-Day", &p.day]);
            }
            if self.history.starting_roster {
                cmd.arg("-UseStartingRoster");
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "history-session")?,
            ))
        })();
        if result.is_ok() {
            self.history.launch = None;
        }
        self.start_task(result, cx);
    }
}
