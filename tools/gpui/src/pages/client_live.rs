
use anyhow::{Context as _, Result, ensure};
use gpui::{ClipboardItem, Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px};
use serde::Deserialize;
use serde_json::Value;

use crate::{Desktop, Field, Page, backend, path_text, reports::Report, tasks::TaskCommand,
    window::{button, card, page_tabs, secondary_menu}};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ClientPanel {
    #[default]
    State,
    Logs,
    Preview,
    Connection,
    Plugins,
}

#[derive(Default)]
pub(crate) struct ClientLive {
    snapshot: Option<Snapshot>,
    source: Option<String>,
    problems_only: bool,
    observed_pid: Option<u32>,
    observed: Option<Snapshot>,
    observed_at: Option<std::time::Instant>,
    preview: Option<gpui::WindowHandle<gpui_component::Root>>,
    preview_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    schema: u8,
    sampled_at: String,
    running: bool,
    pid: Option<u32>,
    version: Option<String>,
    runtime: Runtime,
    logs: Vec<Log>,
}
#[derive(Deserialize)]
struct Runtime {
    state: String,
    reason: Option<String>,
    scene: Option<String>,
    interactive: Option<bool>,
    connection: Option<Connection>,
    battle: Option<Battle>,
}
#[derive(Deserialize)]
struct Connection {
    enabled: Option<bool>,
    remote: Option<bool>,
    ready: Option<bool>,
    synced: Option<bool>,
    phase: Option<String>,
    endpoint: Option<String>,
    error: Option<String>,
}
#[derive(Deserialize)]
struct Battle {
    frame: Option<u64>,
    seconds: Option<f64>,
    paused: Option<bool>,
    finished: Option<bool>,
}
#[derive(Deserialize)]
struct Log {
    id: String,
    label: String,
    available: bool,
    info: String,
    updated: Option<String>,
    lines: Vec<String>,
}

impl Desktop {
    pub(crate) fn observe_running_client(&mut self, cx: &mut Context<Self>) {
        let Some((pid, path)) = self.inspected_running_client(cx) else {
            self.client_live.observed = None;
            self.client_live.observed_pid = None;
            return;
        };
        if self.client_live.observed_pid == Some(pid) { return; }
        self.client_live.observed_pid = Some(pid);
        self.client_live.observed = None;
        let repo = self.repo.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            loop {
                let Ok(Some(visible)) = weak.update(cx, |ui, cx| {
                    (ui.client_live.observed_pid == Some(pid)
                        && ui.inspected_running_client(cx).is_some_and(|(id, _)| id == pid))
                        .then_some(matches!(ui.page, Page::Launch | Page::Client))
                }) else { break; };
                if visible {
                    let (repo, path) = (repo.clone(), path.clone());
                    let state = executor.spawn(async move {
                        let mut cmd = backend::desktop_job(&repo, "client-live").ok()?;
                        let out = cmd.arg("-ConnectionOnly").arg("-GameDir").arg(path).output().ok()?;
                        if !out.status.success() || out.stdout.len() > 16384 { return None; }
                        let state: Snapshot = dtnext_json::from_slice(&out.stdout).ok()?;
                        (state.schema == 1).then_some(state)
                    }).await;
                    let Ok(keep) = weak.update(cx, |ui, cx| {
                        if ui.client_live.observed_pid != Some(pid) { return false; }
                        if state.as_ref().is_some_and(|s| !s.running && s.pid.is_none()
                            && s.runtime.reason.as_deref() == Some("游戏未运行")) {
                            ui.clear_ended_client(pid);
                            ui.client_live.observed = None;
                            ui.client_live.observed_pid = None;
                            if ui.page == Page::Launch {
                                ui.inspect_client(cx);
                            }
                            cx.notify();
                            return false;
                        }
                        ui.client_live.observed = state.filter(|s| s.running && s.pid == Some(pid));
                        ui.client_live.observed_at = Some(std::time::Instant::now());
                        if ui.local_play_synced(cx) {
                            if let Err(error) = ui.profiles.record_progress(&ui.repo, None, true) {
                                ui.profile_cleanup = Some(format!("未更新上次使用时间：{error}"));
                            }
                        }
                        cx.notify();
                        true
                    }) else { break; };
                    if !keep { break; }
                }
                executor.timer(std::time::Duration::from_secs(12)).await;
            }
        }).detach();
    }

    fn local_play_synced(&self, cx: &gpui::App) -> bool {
        let Some(service) = self.service.as_ref().filter(|s| !s.stopping
            && s.work == self.profiles.active().work_dir(&self.repo)
            && self.release().is_ok_and(|r| r.id == s.release_id)) else { return false; };
        let endpoint = format!("http://127.0.0.1:{}", service.game_port);
        self.connections.target == crate::pages::remote_launch::LaunchTarget::Local
            && self.client_live.observed.as_ref().is_some_and(|s|
                self.inspected_running_client(cx).is_some_and(|(pid, _)| s.pid == Some(pid))
                && s.runtime.connection.as_ref().is_some_and(|c|
                    c.remote == Some(false) && c.endpoint.as_deref() == Some(endpoint.as_str())
                    && c.enabled == Some(true) && c.ready == Some(true) && c.synced == Some(true)
                    && c.error.as_deref().is_none_or(str::is_empty)))
    }

    pub(crate) fn running_client_status(&self, cx: &gpui::App) -> Option<String> {
        let (pid, _) = self.inspected_running_client(cx)?;
        use crate::pages::remote_launch::LaunchTarget;
        let state = self.client_live.observed.as_ref()
            .filter(|s| s.pid == Some(pid) && self.client_live.observed_at.is_some_and(|t| t.elapsed().as_secs() < 24));
        let connection = state.and_then(|s| s.runtime.connection.as_ref());
        let local_endpoint = self.service.as_ref().map(|s| s.game_port)
            .or_else(|| self.external_server.as_ref().map(|(s, _)| s.game))
            .map(|port| format!("http://127.0.0.1:{port}"));
        let target = match self.connections.target {
            LaunchTarget::Local => "本机私服",
            LaunchTarget::Official => "官服",
            LaunchTarget::Custom(_) => "第三方服",
        };
        let routed = connection.is_some_and(|c| {
            c.enabled == Some(true) && c.ready == Some(true) && c.error.as_deref().is_none_or(str::is_empty)
                && match self.connections.target {
                    LaunchTarget::Local => c.remote == Some(false) && local_endpoint.is_some() && c.endpoint == local_endpoint,
                    // The read-only bridge only reports the route kind, not an authenticated remote identity.
                    LaunchTarget::Custom(_) | LaunchTarget::Official => false,
                }
        });
        let loaded = routed && connection.is_some_and(|c| c.synced == Some(true));
        let active = loaded && state.is_some_and(|s| s.runtime.interactive == Some(true));
        let connected = if routed { "已连接" } else { "待确认" };
        let save = if loaded { "存档已同步" } else { "存档待确认" };
        let play = if active { "可操作" } else { "操作待游戏确认" };
        Some(format!("进程已启动  ›  {target}{connected}  ›  {save}  ›  {play}"))
    }

    pub(crate) fn refresh_client_live(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Client { return; }
        let input = self.value(Field::GameDir, cx);
        let game = self.require_game_directory(cx);
        self.client_live.snapshot = None;
        self.client_live.source = Some(input);
        let task = (|| -> Result<_> {
            let mut cmd = backend::desktop_job(&self.repo, "client-live")?;
            cmd.arg("-GameDir").arg(path_text(&game?));
            Ok(TaskCommand::json(cmd, backend::report_dir(&self.repo, "client-live")?,
                Report::OnSuccess(Self::receive_client_live)))
        })();
        self.start_task(task, cx);
    }

    fn receive_client_live(&mut self, value: &Value) -> Result<Vec<String>> {
        let snapshot: Snapshot = serde_json::from_value(value.clone()).context("客户端快照格式无效")?;
        ensure!(snapshot.schema == 1 && snapshot.logs.len() <= 12
            && snapshot.logs.iter().all(|log| log.lines.len() <= 100), "客户端快照超出支持范围");
        if let Some(pid) = self.client_live.observed_pid {
            if !snapshot.running && snapshot.runtime.reason.as_deref() == Some("游戏未运行") {
                self.clear_ended_client(pid);
                self.client_live.observed_pid = None;
                self.client_live.observed = None;
            }
        }
        self.client_live.snapshot = Some(snapshot);
        Ok(vec!["已读取客户端诊断快照。".into()])
    }

    pub(crate) fn launch_preview_error(&self) -> Option<String> {
        self.client_live.preview_error.clone()
    }

    pub(crate) fn open_live_preview(&mut self, cx: &mut Context<Self>) {
        self.client_live.preview_error = None;
        if let Some(existing) = self.client_live.preview {
            if existing.update(cx, |_, window, _| window.activate_window()).is_ok() {
                return;
            }
        }
        let result = self.inspected_running_client(cx)
            .context("未检测到游戏；请先启动客户端并重新检测")
            .and_then(|(pid, dir)| super::client_preview::open(pid, std::path::Path::new(&dir), cx));
        match result {
            Ok(window) => self.client_live.preview = Some(window),
            Err(error) => self.client_live.preview_error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(crate) fn render_client_preview_entry(&self, cx: &mut Context<Self>) -> Div {
        let detected = self.inspected_running_client(cx).is_some();
        card(cx, "游戏画面", if detected { "实时预览已运行的客户端，默认只看不操作。" }
            else { "启动游戏后检测客户端，即可打开预览。" })
            .child(div().flex().flex_wrap().gap_2().child(
                button("game-preview-open", "打开画面", true, detected)
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_live_preview(cx)))
            ).when(!detected, |d| d.child(
                button("game-preview-inspect", "检测客户端", false, !self.tasks.busy())
                    .on_click(cx.listener(|ui, _, _, cx| ui.inspect_client(cx)))
            )))
            .when_some(self.client_live.preview_error.clone(), |d, error| d.child(
                div().text_sm().text_color(self.appearance.palette().danger).child(error)
            ))
    }

    pub(crate) fn choose_client_panel(&mut self, panel: ClientPanel, cx: &mut Context<Self>) {
        self.search_select.close();
        self.client_panel = panel;
        if panel == ClientPanel::Plugins {
            self.read_plugin_settings(cx);
        }
        cx.notify();
    }

    pub(crate) fn render_client_workspace(&self, cx: &mut Context<Self>) -> Div {
        let panel = self.client_panel;
        let nav = page_tabs(
            [
                (ClientPanel::State, "client-nav-state", "状态"),
                (ClientPanel::Logs, "client-nav-logs", "日志"),
                (ClientPanel::Preview, "client-nav-preview", "画面"),
                (ClientPanel::Connection, "client-nav-config", "连接配置"),
                (ClientPanel::Plugins, "client-nav-plugins", "插件"),
            ],
            panel, true, cx, Self::choose_client_panel,
        );
        div().flex().flex_col().gap_3().child(nav).child(match panel {
            ClientPanel::State => self.render_client_live(false, cx),
            ClientPanel::Logs => self.render_client_live(true, cx),
            ClientPanel::Preview => self.render_client_preview_entry(cx),
            ClientPanel::Connection => self.render_client(cx),
            ClientPanel::Plugins => self.render_plugin_settings(cx),
        })
    }

    fn render_client_live(&self, logs: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.client_live;
        let input = self.value(Field::GameDir, cx);
        let busy = self.tasks.busy();
        let snapshot = state.snapshot.as_ref().filter(|_| state.source.as_deref() == Some(input.as_str()));
        let title = if logs { "客户端日志" } else { "客户端状态" };
        let action = match (logs, snapshot.is_some()) {
            (_, true) => "刷新",
            (true, _) => "读取日志",
            _ => "读取状态",
        };
        let mut panel = card(cx, title, if snapshot.is_some() { "" } else if logs {
            "只读取本机的脱敏日志。"
        } else { "查看当前游戏进程、场景和连接状态。" });
        let mut controls = div().flex().flex_wrap().items_center().gap_2()
            .child(button("refresh-client-live", action, true, !busy)
                .on_click(cx.listener(|ui, _, _, cx| ui.refresh_client_live(cx))));
        let Some(snap) = snapshot else {
            return panel.child(controls)
                .when(busy && self.tasks.origin == Some(Page::Client), |d| d.child("正在读取…"));
        };
        if !logs {
            panel = panel.child(controls);
            let process = if snap.running {
                format!("游戏进程运行中 · PID {}", snap.pid.unwrap_or(0))
            } else { "未确认有正在运行的客户端".into() };
            panel = panel.child(format!("{process} · PC {} · 采样 {}", snap.version.as_deref().unwrap_or("未知"), snap.sampled_at));
            if snap.runtime.state == "ready" {
                panel = panel.child(format!("场景　{}", snap.runtime.scene.as_deref().filter(|s| !s.is_empty()).unwrap_or("未知")));
                if let Some(c) = &snap.runtime.connection {
                    let mode = if c.remote == Some(true) { "第三方服" } else if c.enabled == Some(true) { "本机私服" } else { "私服桥接未启用" };
                    let status = if c.synced == Some(true) { "已同步" } else if c.ready == Some(true) { "已就绪，未同步" } else { "未就绪" };
                    panel = panel.child(format!("连接　{mode} · {} · {}", if c.enabled == Some(true) { status } else { "不是官服登录状态" },
                        c.phase.as_deref().unwrap_or("阶段未知")));
                    if c.enabled == Some(true) {
                        if let Some(endpoint) = &c.endpoint { panel = panel.child(endpoint.clone()); }
                        if let Some(err) = c.error.as_ref().filter(|s| !s.is_empty()) { panel = panel.child(format!("连接错误　{err}")); }
                    }
                }
                if let Some(b) = &snap.runtime.battle {
                    let phase = if b.finished == Some(true) { "已结束" } else if b.paused == Some(true) { "已暂停" } else { "局内" };
                    let seconds = b.seconds.map(|n| format!("{n:.1} 秒")).unwrap_or_else(|| "时间未知".into());
                    panel = panel.child(format!("战斗　{phase} · {seconds} · 帧 {}", b.frame.map(|n| n.to_string()).unwrap_or_else(|| "未知".into())));
                }
            } else if let Some(reason) = &snap.runtime.reason {
                panel = panel.child(reason.clone());
            }
            return panel;
        }
        let chosen = snap.logs.iter().find(|log| log.id == self.client_log_source).or(snap.logs.first());
        let Some(log) = chosen else { return panel.child(controls).child("暂无日志。"); };
        controls = controls
            .child(secondary_menu("client-log-source-menu", log.label.clone(),
                snap.logs.iter().map(|log| (log.id.clone(), log.label.clone(), true)).collect(),
                Some(log.id.clone()), cx,
                |ui, id, _, _| { ui.client_log_source = id; }))
            .child(button("client-log-problems", if state.problems_only { "显示全部" } else { "只看警告和错误" }, false, true)
                .on_click(cx.listener(|ui, _, _, cx| { ui.client_live.problems_only = !ui.client_live.problems_only; cx.notify(); })));
        {
            let lines: Vec<_> = log.lines.iter().filter(|line| !state.problems_only || crate::log_view::is_problem(line)).collect();
            let copy = lines.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n");
            panel.child(controls.when(!copy.is_empty(), |row| row.child(
                button("copy-client-log", "复制脱敏日志", false, true)
                    .on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))))
                .child(div().text_sm().text_color(self.appearance.palette().muted).child(format!("{}{}", log.info,
                    log.updated.as_ref().map(|t| format!(" · 更新 {t}")).unwrap_or_default())))
                .when(log.available, |view| {
                    view.child(div().id("client-log-content").max_h(px(350.)).overflow_y_scroll().bg(self.appearance.palette().surface).rounded_md().p_3().flex().flex_col().gap_1()
                        .when(lines.is_empty(), |d| d.child(if state.problems_only { "此快照未匹配到警告或错误。" } else { "这份日志没有可显示的内容。" }))
                        .children(lines.into_iter().map(|line| crate::log_view::row(line.clone(), self.appearance.palette()))))
                })
        }
    }
}
