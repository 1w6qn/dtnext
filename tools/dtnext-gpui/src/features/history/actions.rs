use super::state::{Activity, Phase};
use crate::{
    Desktop, Field, Page, backend, history_key, launch_path, launch_value, path_text,
    commands::Tool, reports::{Report, preview}, tasks::TaskCommand,
    flows::history_launch::{HistorySelection, Verification},
};
use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context};
use serde::Deserialize;
use serde_json::Value;
use std::{path::PathBuf, process::Command};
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
    pub(super) fn history_root(&self, standalone: bool) -> Result<PathBuf> {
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

    pub(super) fn verified_history(&self, cx: &App) -> Result<(&HistorySelection, &Verification)> {
        self.history.flow.verified(&self.history_selection(cx)?)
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
        self.history.flow.begin(selection);
        Ok(TaskCommand::json(
            cmd,
            dir,
            Report::OnSuccess(Self::apply_history_check),
        ))
    }

    fn apply_history_check(&mut self, r: &Value) -> Result<Vec<String>> {
        self.history.flow.verify(r)?;
        Ok(preview(r, 120))
    }
    fn apply_history_list(&mut self, r: &Value) -> Result<Vec<String>> {
        let rows = Vec::<Activity>::deserialize(&r["activities"]).context("活动目录格式错误")?;
        let count = rows.len();
        self.history.catalog = Some(rows);
        Ok(vec![format!("找到 {count} 个已结束活动。")])
    }

    pub(super) fn history_roster_service(&self) -> Option<&crate::service::LocalService> {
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
            self.history.flow.clear();
        }
        self.start_task(result, cx);
    }
}
