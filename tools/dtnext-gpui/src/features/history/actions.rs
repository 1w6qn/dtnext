use super::state::{Activity, Catalog, Phase, Readiness};
use crate::{
    Desktop, Field, Page, backend, history_key, launch_path, launch_value, path_text,
    flows::history_launch::{CacheStatus, HistoryLaunchFlow, HistorySelection, Verification},
    reports::{Report, preview},
    tasks::TaskCommand,
};
use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context};
use serde::Deserialize;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
pub(super) struct HistoryList {
    #[serde(rename = "contentHash")]
    pub(super) content_hash: String,
    pub(super) activities: Vec<Activity>,
}

fn resolve_history_package(release: Result<PathBuf>) -> Result<PathBuf> {
    if let Some(package) = launch_path("PACKAGE")? {
        ensure!(
            package.join("manifest.json").is_file(),
            "没有找到历史内容包 manifest.json"
        );
        return Ok(package);
    }
    release
}

fn history_server(repo: &Path) -> Result<PathBuf> {
    let exe = match launch_path("SERVEREXE")? {
        Some(exe) => exe,
        None => backend::tool_binary(repo, "server")?,
    };
    ensure!(exe.is_file(), "缺少 dtnext.exe，请先构建服务");
    Ok(exe)
}

fn history_command(repo: &Path) -> Result<Command> {
    let mut cmd = backend::command(&history_server(repo)?, repo);
    let scratch = backend::subdirs(repo, &["tmp", "temp"])?;
    backend::scratch_environment(&mut cmd, &scratch);
    Ok(cmd)
}

fn catalog_command(repo: &Path, package: &Path) -> Result<Command> {
    let mut cmd = history_command(repo)?;
    cmd.arg("--package")
        .arg(path_text(package))
        .args(["--history-list", "--history-list-json"]);
    Ok(cmd)
}

pub(super) fn read_catalog(repo: &Path, package: &Path) -> Result<HistoryList> {
    let out = catalog_command(repo, package)?
        .output()
        .context("无法启动活动目录读取工具")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if let Some(line) = stderr.lines().rev().map(str::trim).find(|line| !line.is_empty()) {
            let detail: String = dtnext_log::sanitize(line).chars().take(256).collect();
            anyhow::bail!("读取活动目录失败（{}） · {detail}", out.status);
        }
        anyhow::bail!("读取活动目录失败（{}）", out.status);
    }
    ensure!(out.stdout.len() <= 2 * 1024 * 1024, "活动目录超过读取上限");
    let report: HistoryList = dtnext_json::from_slice(&out.stdout).context("活动目录格式错误")?;
    ensure!(backend::hex64(&report.content_hash), "活动目录缺少有效的内容包摘要");
    Ok(report)
}

fn history_check_args(cmd: &mut Command, selection: &HistorySelection) -> Result<()> {
    ensure!(
        history_key(&selection.activity) && history_key(&selection.slot),
        "活动 ID 和槽名只能包含字母、数字、下划线和连字符（1–96 字符）"
    );
    cmd.arg("--package")
        .arg(path_text(&selection.package))
        .args([
            "--history-activity",
            &selection.activity,
            "--history-slot",
            &selection.slot,
            "--history-content-hash",
            &selection.content_hash,
            "--history-assets",
            "windows",
            "--history-check",
            "--history-cache-only",
            "--history-local-availability",
        ])
        .arg("--history-root")
        .arg(path_text(&selection.root))
        .arg("--history-asset-root")
        .arg(path_text(&selection.asset_root));
    if selection.rewards {
        cmd.arg("--history-rewards");
    } else if !selection.day.is_empty() {
        cmd.arg("--history-day").arg(&selection.day);
    }
    Ok(())
}

fn cache_receipt(flow: &HistoryLaunchFlow) -> Option<(&HistorySelection, Readiness)> {
    match flow {
        HistoryLaunchFlow::Ready { selection, verification } => {
            let readiness = if verification.availability.status != CacheStatus::Complete {
                Readiness::Missing
            } else if verification.time > selection.window[1] {
                Readiness::RewardsOnly
            } else {
                Readiness::Cached
            };
            Some((selection,readiness))
        }
        HistoryLaunchFlow::Unavailable { selection, .. } => Some((selection,Readiness::Missing)),
        _ => None,
    }
}

/// One offline process at a time, for the visible cards only. Verifies exactly
/// the same receipt fields as a manual preflight without reusing its launch token.
fn read_cache_status(repo: &Path, selection: HistorySelection) -> Result<Readiness> {
    let mut cmd = history_command(repo)?;
    history_check_args(&mut cmd, &selection)?;
    let output = cmd.output().context("无法读取历史资源")?;
    ensure!(output.status.success() && output.stdout.len() <= 2 * 1024 * 1024,
        "历史资源预检未完成");
    let receipt: Value = dtnext_json::from_slice(&output.stdout)?;
    let mut flow = HistoryLaunchFlow::default();
    // No file report or shared task directory: this process owns its stdout.
    flow.begin(selection, repo.to_path_buf());
    flow.verify(&receipt, repo)?;
    Ok(cache_receipt(&flow).context("无预检结果")?.1)
}

impl Desktop {
    pub(super) fn check_history_cards(&mut self, ids: &[String], cx: &mut Context<Self>) {
        if self.history.cache.checking || self.tasks.busy() || ids.is_empty() { return; }
        let Catalog::Ready { rows, package, hash } = &self.history.catalog else { return; };
        let paths = self.history_root(self.history.standalone)
            .and_then(|root| Ok((root, launch_path("ASSETROOT")?
                .unwrap_or_else(|| self.repo.join("data/resource-cache/resource-history")))));
        let (root, asset_root) = match paths {
            Ok(paths) => paths,
            Err(error) => { self.tasks.status = error.to_string(); cx.notify(); return; }
        };
        let slot = self.value(Field::HistorySlot, cx);
        let selections = rows.iter().filter(|row| ids.contains(&row.id)).map(|row| HistorySelection {
            package: package.clone(), asset_root: asset_root.clone(), root: root.clone(),
            content_hash: hash.clone(), slot: slot.clone(), expected_clock: None,
            activity: row.id.clone(), window: [row.start, row.end, row.reward_end],
            day: String::new(), rewards: false,
        }).collect::<Vec<_>>();
        let generation = self.history.catalog_generation;
        let repo = self.repo.clone();
        self.history.cache.checking = true;
        self.history.cache.failed = 0;
        let epoch = self.history.cache.epoch;
        // While running, don't move the cards underneath the user's cursor.
        let task = cx.background_executor().spawn(async move {
            selections.into_iter().map(|selection| {
                let id = selection.activity.clone();
                (id, read_cache_status(&repo, selection).ok())
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |weak, cx| {
            let results = task.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.history.catalog_generation != generation || ui.history.cache.epoch != epoch { return; }
                let cache = &mut ui.history.cache;
                cache.checking = false;
                for (id, result) in results {
                    if let Some(status) = result {
                        cache.entries.insert(id, status);
                    } else {
                        cache.entries.remove(&id);
                        cache.failed += 1;
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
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

    pub(crate) fn ensure_history_catalog(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::History && self.history.saved.as_ref().is_some_and(|s| s.needs_refresh) {
            self.load_history_slots(cx);
        }
        if matches!(self.page, Page::Launch | Page::History)
            && matches!(self.history.catalog, Catalog::Idle)
        {
            self.load_history_catalog(cx);
        }
    }

    pub(super) fn load_history_catalog(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.history.catalog, Catalog::Idle | Catalog::Failed(_)) {
            return;
        }
        let release = self.release().map(|release| release.package.clone());
        if release.is_err() && launch_value("PACKAGE").is_empty() {
            return;
        }

        self.history.catalog = Catalog::Loading;
        let generation = self.history.catalog_generation;
        let repo = self.repo.clone();
        let task = cx.background_executor().spawn(async move {
            let package = resolve_history_package(release)?;
            let report = read_catalog(&repo, &package)?;
            Ok::<_, anyhow::Error>(Catalog::Ready {
                rows: report.activities,
                package,
                hash: report.content_hash,
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.history.catalog_generation == generation {
                    ui.history.catalog = match result {
                        Ok(catalog) => catalog,
                        Err(error) => Catalog::Failed(format!("{error:#}")),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn history_list_command(&self) -> Result<TaskCommand> {
        let repo = self.repo.clone();
        let release = self.release().map(|release| release.package.clone());
        let dir = backend::report_dir(&repo, "history")?;
        Ok(TaskCommand::deferred_json(
            move || catalog_command(&repo, &resolve_history_package(release)?),
            dir,
            Report::OnSuccess(Self::summarize_history_list),
        ))
    }

    fn history_selection(&self, cx: &App) -> Result<HistorySelection> {
        let (package, content_hash, expected_clock, slot, root) =
            if let Some(saved) = self.history.restored_slot() {
                let package = saved.package.as_ref().context("未找到原内容包")?;
                let time = saved.time.as_ref().map_err(|reason| anyhow::anyhow!("{reason}"))?;
                (package.path.clone(), saved.hash.clone(), Some(*time), saved.name.clone(), saved.root.clone())
            } else {
                let Catalog::Ready { package, hash, .. } = &self.history.catalog else {
                    anyhow::bail!("请先读取活动目录");
                };
                (package.clone(), hash.clone(), None, self.value(Field::HistorySlot, cx), self.history_root(self.history.standalone)?)
            };
        let row = self.history.activity().context("请从目录选择活动期次")?;
        let asset_root = launch_path("ASSETROOT")?
            .unwrap_or_else(|| self.repo.join("data/resource-cache/resource-history"));
        Ok(HistorySelection {
            package,
            asset_root,
            window:[row.start,row.end,row.reward_end],
            content_hash,
            expected_clock,
            activity: row.id.clone(),
            slot,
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
            root,
        })
    }

    pub(super) fn verified_history(&self, cx: &App) -> Result<(&HistorySelection, &Verification)> {
        self.history.flow.verified(&self.history_selection(cx)?)
    }
    pub(super) fn history_availability(&self, cx: &App) -> Option<&crate::flows::history_launch::Availability> {
        self.history.flow.availability(&self.history_selection(cx).ok()?)
    }

    pub(crate) fn history_check_command(&mut self, cx: &App) -> Result<TaskCommand> {
        let mut cmd = history_command(&self.repo)?;
        let selection = self.history_selection(cx)?;
        history_check_args(&mut cmd, &selection)?;
        if self.history.saved.is_none() && selection.day.is_empty() && !selection.rewards {
            self.history.cache.entries.remove(&selection.activity);
        }
        let dir = backend::report_dir(&self.repo, "history")?;
        self.history.flow.begin(selection, dir.clone());
        Ok(TaskCommand::json(
            cmd,
            dir,
            Report::OnSuccess(Self::apply_history_check),
        ))
    }

    fn apply_history_check(&mut self, r: &Value) -> Result<Vec<String>> {
        let directory = self.tasks.directory.as_deref().context("预检报告缺少任务目录")?;
        self.history.flow.verify(r, directory)?;
        if self.history.saved.is_none()
            && let Some((selection, status)) = cache_receipt(&self.history.flow)
            // List entries always describe the slot's resume time, never an uncommitted day preview.
            && selection.day.is_empty() && !selection.rewards
            && let Catalog::Ready { package, hash, .. } = &self.history.catalog
            && package == &selection.package && hash == &selection.content_hash
        {
            self.history.cache.entries.insert(selection.activity.clone(), status);
        }
        Ok(preview(r, 120))
    }
    fn summarize_history_list(&mut self, r: &Value) -> Result<Vec<String>> {
        let report = HistoryList::deserialize(r).context("活动目录格式错误")?;
        let count = report.activities.len();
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
            ensure!(verified.availability.status != crate::flows::history_launch::CacheStatus::InvalidObjects,
                "本地历史对象存在异常，请补回原版本后重新核对");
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
            .arg(path_text(&history_server(&self.repo)?))
            .arg("-HistoryRoot")
            .arg(path_text(&p.root));
            cmd.arg("-AssetRoot").arg(path_text(&p.asset_root));
            if let Some(path) = launch_path("INSTALLSTATEPATH")? {
                cmd.arg("-InstallStatePath").arg(path_text(&path));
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
            // A launched activity may have advanced the saved clock; never reuse its old index entry.
            if let Some((selection,_)) = cache_receipt(&self.history.flow) {
                self.history.cache.entries.remove(&selection.activity);
            }
            self.history.flow.clear();
        }
        self.start_task(result, cx);
    }
}
