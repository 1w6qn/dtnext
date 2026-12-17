//! Polls the existing official account reader; a private save is never a sync target.
use std::time::Duration;

use anyhow::ensure;
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::button::{Button, ButtonVariants};
use serde_json::Value;

use super::time_label;
use crate::{
    Desktop,
    window::{button, card},
};

const INTERVALS: [u64; 3] = [5, 15, 30];

#[derive(Default)]
pub(super) struct AutoSync {
    index: usize,
    run: Option<u64>,
    generation: u64,
    pub(super) reading: bool,
    pub(super) last_success: Option<i64>,
    pub(super) notice: Option<String>,
}

impl AutoSync {
    pub(super) fn stop(&mut self) {
        self.run = None;
        self.notice = None;
    }

    pub(super) fn record_success(&mut self) {
        self.last_success = Some(chrono::Utc::now().timestamp());
        self.notice = None;
    }
}

impl Desktop {
    fn toggle_official_auto_sync(&mut self, cx: &mut Context<Self>) {
        let signed_in = self.official.signed_in();
        let sync = &mut self.official.auto_sync;
        if sync.run.is_some() {
            sync.stop();
            cx.notify();
            return;
        }
        if sync.reading || self.tasks.busy() || !signed_in {
            return;
        }
        let generation = sync.generation.wrapping_add(1);
        sync.generation = generation;
        sync.run = Some(generation);
        sync.notice = None;
        let delay = Duration::from_secs(60 * INTERVALS[sync.index]);
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            loop {
                let Ok(next) = weak.update(cx, |ui, cx| {
                    if ui.official.auto_sync.run != Some(generation) {
                        return None;
                    }
                    if ui.tasks.busy() {
                        return Some(None);
                    }
                    let command = ui.official_sync_process();
                    ui.official.auto_sync.reading = command.is_ok();
                    cx.notify();
                    Some(Some(command))
                }) else {
                    break;
                };
                let command = match next {
                    None => break,
                    Some(None) => {
                        executor.timer(Duration::from_secs(5)).await;
                        continue;
                    }
                    Some(Some(command)) => command,
                };
                let result = executor
                    .spawn(async move {
                        let output = command?.output()?;
                        // Do not display or persist child stderr in an unattended job.
                        ensure!(
                            output.status.success(),
                            "读取未完成。可用「刷新账号数据」查看原因；必要时重新登录。"
                        );
                        ensure!(output.stdout.len() <= 2 * 1024 * 1024, "账号摘要超过限制。");
                        let result: Value = dtnext_json::from_slice(&output.stdout)?;
                        ensure!(result["kind"] == "sync", "账号摘要格式无效。");
                        Ok::<_, anyhow::Error>(result)
                    })
                    .await;
                let Ok(keep_running) = weak.update(cx, |ui, cx| {
                    ui.official.auto_sync.reading = false;
                    if ui.official.auto_sync.run != Some(generation) {
                        cx.notify();
                        return false;
                    }
                    let received =
                        result.and_then(|data| {
                            ensure!(
                                ui.official.session.as_ref().is_some_and(
                                    |s| data["account"]["uid"].as_str() == Some(s.uid.as_str())
                                ),
                                "官服账号已切换，请重新登录。"
                            );
                            ui.receive_official_login(&data)?;
                            Ok(())
                        });
                    if let Err(error) = received {
                        ui.official.auto_sync.stop();
                        ui.official.auto_sync.notice = Some(format!("自动同步已暂停：{error}"));
                    }
                    cx.notify();
                    ui.official.auto_sync.run == Some(generation)
                }) else {
                    break;
                };
                if !keep_running {
                    break;
                }
                executor.timer(delay).await;
            }
        })
        .detach();
    }

    pub(super) fn render_official_auto_sync(&self, cx: &mut Context<Self>) -> Div {
        let sync = &self.official.auto_sync;
        let p = self.appearance.palette();
        let running = sync.run.is_some();
        let busy = self.tasks.busy();
        card(
            cx,
            "自动同步官服快照",
            "仅在桌面应用开启时运行，只更新官服只读快照；不会覆盖任何私服存档。",
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(INTERVALS.iter().enumerate().map(|(i, minutes)| {
                    let item =
                        Button::new(("official-sync-interval", i)).label(format!("{minutes} 分钟"));
                    let item = if sync.index == i {
                        item.primary()
                    } else {
                        item
                    };
                    use gpui_component::Disableable;
                    item.disabled(running || sync.reading).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.official.auto_sync.index = i;
                            cx.notify();
                        },
                    ))
                }))
                .child(
                    button(
                        "toggle-official-sync",
                        if running {
                            "停止自动同步"
                        } else {
                            "启用自动同步"
                        },
                        !running,
                        running || (!sync.reading && !busy),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.toggle_official_auto_sync(cx))),
                ),
        )
        .child(
            div()
                .text_sm()
                .text_color(p.muted)
                .child(if sync.reading && running {
                    "正在读取官服账号…"
                } else if sync.reading {
                    "已停止后续同步，本次读取正在结束…"
                } else if running {
                    "运行中；有其他任务时等待。"
                } else {
                    "自动同步已关闭。"
                }),
        )
        .when_some(sync.last_success, |elem, at| {
            elem.child(
                div()
                    .text_sm()
                    .child(format!("最近成功　{}", time_label(at))),
            )
        })
        .when_some(sync.notice.clone(), |elem, message| {
            elem.child(div().text_sm().text_color(p.warning).child(message))
        })
    }
}
