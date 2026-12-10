use std::{
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use gpui::{App, Entity, Window};

use crate::{Desktop, Page, commands::Tool};

pub(crate) struct Smoke {
    history: bool,
    assets: bool,
    resource_root: String,
    stage: String,
}
impl Smoke {
    pub(crate) fn parse() -> Result<Option<Self>> {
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
            history || assets,
            "未知启动选项：{flag}"
        );
        let mut next = || {
            args.next()
                .context("需要资源根目录及对应的活动 ID 或配置")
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
                ui.run(Tool::AssetAudit, cx);
                return;
            }
            if self.history {
                ui.release_root.update(cx, |input, cx| {
                    input.set_value(self.resource_root, window, cx)
                });
                ui.page = Page::History;
                ui.refresh_releases(cx);
            }
        });
    }

    pub(crate) fn run(
        self,
        window: &mut Window,
        desktop: &Entity<Desktop>,
        cx: &mut App,
        success_flag: Arc<AtomicBool>,
    ) {
        let history = self.history;
        let mut history_activity = history.then(|| self.stage.clone());
        let assets = self.assets;
        self.start(window, desktop, cx);
        let last = desktop.downgrade();
        let timer = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            let now = std::time::Instant::now();
            loop {
                timer.timer(Duration::from_millis(150)).await;
                let Ok(state) = last.update(cx, |ui, cx| {
                    if ui.tasks.busy() {
                        if now.elapsed() > Duration::from_secs(180) {
                            ui.tasks.cancel();
                        }
                        return None;
                    }
                    if history_activity.is_some() && ui.history.catalog_loading() {
                        if now.elapsed() > Duration::from_secs(180) {
                            return Some((false, None, "读取活动目录超时。".into()));
                        }
                        return None;
                    }
                    if let Some(id) = history_activity.take() {
                        if let Err(error) = ui.history.select(&id) {
                            return Some((false, ui.tasks.directory.clone(), format!("{error:#}；{}", ui.tasks.status)));
                        }
                        ui.run(Tool::HistoryCheck, cx);
                        if ui.tasks.busy() {
                            return None;
                        }
                    }
                    let ok = if assets {
                        ui.tasks.status == "报告已生成。"
                            && ui
                                .tasks
                                .lines
                                .iter()
                                .any(|s| s.contains("\"resVersion\""))
                    } else if history {
                        ui.tasks.status == "报告已生成。"
                            && ui
                                .tasks
                                .lines
                                .iter()
                                .any(|s| s.contains("\"resVersion\""))
                    } else {
                        false
                    };
                    Some((ok, ui.tasks.directory.clone(), ui.tasks.status.clone()))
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
                            } else {
                                "offline history"
                            },
                            dir.expect("report directory").display()
                        );
                    } else {
                        dtnext_log::diagnostic!("GPUI native smoke: {status} ({dir:?})");
                    }
                    let _ = cx.update(|cx| cx.quit());
                    break;
                }
            }
        })
        .detach();
    }
}
