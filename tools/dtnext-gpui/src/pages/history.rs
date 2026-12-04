mod view;

use crate::{
    Desktop, Field, backend, history_key, input, launch_path, launch_value, path_text,
    reports::{Report, preview},
    tasks::TaskCommand,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};
use serde_json::Value;
use std::{path::PathBuf, process::Command};

pub(crate) struct HistoryPage {
    pub results: Vec<(String, String)>,
    pub filter: String,
    pub search: Entity<InputState>,
    pub activity: Entity<InputState>,
    pub slot: Entity<InputState>,
    pub day: Entity<InputState>,
    pub rewards: bool,
    pub standalone: bool,
    pub starting_roster: bool,
    launch: Option<HistoryLaunch>,
}

impl HistoryPage {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let page = Self {
            results: Vec::new(),
            filter: String::new(),
            search: input(window, cx, "搜索活动名称或 ID", String::new()),
            activity: input(window, cx, "活动 ID", String::new()),
            slot: input(window, cx, "存档槽名", "default".into()),
            day: input(window, cx, "留空继续已有进度；否则 1–366", String::new()),
            rewards: false,
            standalone: false,
            starting_roster: false,
            launch: None,
        };
        for field in [&page.activity, &page.slot, &page.day] {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }).detach();
        }
        page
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
    verified: Option<(i64, String)>,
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
    fn history_command(&self) -> Result<Command> {
        let mut cmd = backend::command(&self.history_server()?, &self.repo);
        let scratch = backend::subdirs(&self.repo, &["tmp", "temp"])?;
        backend::scratch_environment(&mut cmd, &scratch);
        Ok(cmd)
    }

    pub(crate) fn history_list_command(&self) -> Result<TaskCommand> {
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
            activity: self.value(Field::HistoryActivity, cx),
            slot: self.value(Field::HistorySlot, cx),
            day: self.value(Field::HistoryDay, cx),
            rewards: self.history.rewards,
            standalone: self.history.standalone,
        })
    }

    pub(crate) fn verified_history(&self, cx: &App) -> Result<(&HistorySelection, i64, &str)> {
        let plan = self.history.launch.as_ref().context("请先检查该历史活动")?;
        ensure!(self.history_selection(cx)? == plan.selection, "活动、日期、槽位或所选发布已变化，请重新检查");
        let (time, version) = plan.verified.as_ref().context("历史活动未通过检查")?;
        Ok((&plan.selection, *time, version))
    }

    pub(crate) fn history_check_command(&mut self, cx: &App) -> Result<TaskCommand> {
        let mut cmd = self.history_command()?;
        let selection = self.history_selection(cx)?;
        ensure!(
            history_key(&selection.activity) && history_key(&selection.slot),
            "活动 ID 和槽名只能包含字母、数字、下划线和连字符（1–96 字符）"
        );
        ensure!(
            selection.day.is_empty() || !selection.rewards,
            "指定日期与领奖期不能同时使用"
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
            let day: u32 = selection.day.parse().context("活动日须为 1–366 的整数")?;
            ensure!((1..=366).contains(&day), "活动日须为 1–366 的整数");
            cmd.arg("--history-day").arg(day.to_string());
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
        plan.verified = Some((time, version.to_owned()));
        self.history.launch = Some(plan);
        Ok(preview(r, 120))
    }

    fn apply_history_list(&mut self, r: &Value) -> Result<Vec<String>> {
        let rows = r["activities"].as_array().context("活动目录格式错误")?;
        self.history.results = rows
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
            self.history.results.len()
        )])
    }

    pub(crate) fn enter_history(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<_> {
            let (p, time, version) = self.verified_history(cx)?;
            let game = self.value(Field::GameDir, cx);
            let mut cmd = backend::desktop_script(&self.repo, "start-history.ps1")?;
            cmd.args([
                "-EnterActivity",
                &p.activity,
                "-Slot",
                &p.slot,
                "-ExpectedResourceVersion",
                version,
                "-ExpectedHistoryTime",
                &time.to_string(),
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
            if self.history.starting_roster {
                cmd.arg("-UseStartingRoster");
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "history-session")?,
            ))
        })();
        self.history.launch = None;
        self.start_task(result, cx);
    }
}
