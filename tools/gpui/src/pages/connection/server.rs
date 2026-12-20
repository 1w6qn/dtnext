use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::{
    Desktop, Page, game_ui::glyph, path_text,
    service::LocalService,
    service_status::Discovery,
    window::{button, card, page_tabs},
};

struct StopPreview {
    pid: u32,
    slot: String,
    release: String,
    client: Option<u32>,
    at: std::time::Instant,
}

#[derive(Default)]
pub(crate) struct ServerPage {
    stop_preview: Option<StopPreview>,
    tab: ServerTab,
    pub(super) old_saves_open: bool,
    pub(super) advanced_open: bool,
    following: bool,
    query_directory: Option<Option<PathBuf>>,
    log_pid: Option<u32>,
    log: Option<LogTail>,
    log_open_error: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ServerTab {
    #[default]
    Overview,
    Settings,
    Logs,
    Diagnostics,
}

impl ServerPage {
    pub(crate) fn workspace_section(&self) -> usize { self.tab as usize }
}

impl ServerTab {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Overview, "server-overview-tab", "总览"),
        (Self::Settings, "server-settings-tab", "启动设置"),
        (Self::Logs, "server-logs-tab", "日志"),
        (Self::Diagnostics, "server-diagnostics-tab", "诊断"),
    ];
}

#[derive(PartialEq, Eq)]
struct LogTail {
    path: PathBuf,
    lines: Vec<String>,
    readable: bool,
}

impl LogTail {
    fn read(path: PathBuf) -> Self {
        match tail(&path) {
            Ok(lines) => Self {
                path,
                lines,
                readable: true,
            },
            Err(_) => Self {
                path,
                lines: Vec::new(),
                readable: false,
            },
        }
    }
}

#[cfg(windows)]
fn reveal_log(path: &Path) -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;

    anyhow::ensure!(path.is_file(), "日志文件已移动或删除");
    let path = path_text(path);
    anyhow::ensure!(!path.contains('"'), "日志路径无效");
    let windows = std::env::var_os("SystemRoot").ok_or_else(|| anyhow::anyhow!("找不到 Windows 目录"))?;
    let explorer = PathBuf::from(windows).join("explorer.exe");
    // Explorer expects /select,"path" as an unquoted switch followed by a quoted path.
    std::process::Command::new(explorer)
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()?;
    Ok(())
}

fn tail(path: &Path) -> std::io::Result<Vec<String>> {
    dtnext_log::tail(path, 64 * 1024, 50, 640)
}

impl Desktop {
    pub(crate) fn set_service_log(&mut self, service: &LocalService) {
        self.service_log = Some(service.log.clone());
        self.server_page.log_pid = Some(service.id());
        self.server_page.log = None;
        self.server_page.log_open_error = None;
    }

    fn visible_service_log(&self) -> Option<&PathBuf> {
        self.service_log.as_ref().filter(|_| self.external_server.is_none())
    }

    pub(crate) fn start_server_log_follow(&mut self, cx: &mut Context<Self>) {
        if !self.showing_server_logs() || self.server_page.following {
            return;
        }
        self.server_page.following = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(path) = this.update(cx, |ui, _| {
                    if ui.showing_server_logs() {
                        Some(ui.visible_service_log().cloned())
                    } else {
                        ui.server_page.following = false;
                        None
                    }
                }) else {
                    break;
                };
                let Some(path) = path else { break };
                let value = if let Some(path) = path {
                    Some(executor.spawn(async move { LogTail::read(path) }).await)
                } else {
                    None
                };
                let Ok(active) = this.update(cx, |ui, cx| {
                    if !ui.showing_server_logs() {
                        ui.server_page.following = false;
                        return false;
                    }
                    if value.as_ref().map(|log| &log.path) == ui.visible_service_log()
                        && ui.server_page.log != value
                    {
                        ui.server_page.log = value;
                        cx.notify();
                    }
                    true
                }) else {
                    break;
                };
                if !active {
                    break;
                }
                executor.timer(Duration::from_secs(2)).await;
            }
        })
        .detach();
    }

    fn showing_server_logs(&self) -> bool {
        self.page == Page::Server && self.server_page.tab == ServerTab::Logs
    }

    pub(crate) fn select_server_tab(&mut self, tab: ServerTab, cx: &mut Context<Self>) {
        self.server_page.tab = tab;
        self.task_details = false;
        self.start_server_log_follow(cx);
        cx.notify();
    }

    pub(crate) fn open_server_overview(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Server, cx);
        self.select_server_tab(ServerTab::Overview, cx);
    }

    pub(crate) fn open_server_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Server, cx);
        self.select_server_tab(ServerTab::Settings, cx);
    }

    pub(crate) fn inspect_server(
        &mut self,
        kind: &'static str,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.tasks.busy() {
            self.select_server_tab(ServerTab::Diagnostics, cx);
            self.inspect(kind, key, cx);
            self.server_page.query_directory = Some(self.tasks.directory.clone());
        }
    }

    pub(crate) fn discard_inactive_server_query(&mut self) -> bool {
        if self.service.as_ref().is_some_and(|s| !s.stopping) { return false; }
        self.room_cursor = None;
        if self.tasks.busy() || self.tasks.origin != Some(Page::Server)
            || self.server_page.query_directory.as_ref() != Some(&self.tasks.directory)
        {
            return false;
        }
        self.server_page.query_directory = None;
        self.tasks.origin = None;
        self.tasks.directory = None;
        self.tasks.lines.clear();
        self.tasks.status.clear();
        self.tasks.visual = None;
        self.task_details = false;
        true
    }

    pub(crate) fn preview_service_stop(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.service.as_ref().filter(|s| !s.stopping) else { return; };
        self.server_page.stop_preview = Some(StopPreview {
            pid: s.id(), slot: s.slot.clone(), release: s.release_id.clone(),
            client: self.inspected_running_client(cx).map(|(id, _)| id),
            at: std::time::Instant::now(),
        });
        self.open_server_overview(cx);
    }

    fn confirm_service_stop(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.server_page.stop_preview.take() else { return; };
        if self.tasks.busy() || self.block_squad_exit("停服", cx) { return; }
        let client = self.inspected_running_client(cx).map(|(id, _)| id);
        let Some(service) = &mut self.service else { return; };
        if service.id() != preview.pid || service.slot != preview.slot || service.release_id != preview.release
            || client != preview.client || preview.at.elapsed().as_secs() > 60
        {
            self.service_status = "实例、客户端或确认时效已经改变，未停服。请重新核对。".into();
        } else if let Err(error) = service.stop() {
            self.service_status = format!("未能确认停服：{error:#}");
        } else {
            self.saves.invalidate_preview();
            self.local_status = crate::service_status::Status::new(crate::service_status::State::Stopping);
            self.discard_inactive_server_query();
            self.service_status = "已请求停服，正在等待保存回执。".into();
        }
        cx.notify();
    }

    fn reconnect_hosted_server(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.service.is_some() || self.profile_error.is_some()
            || self.server_watch.discovery != Discovery::Idle || self.block_squad_exit("接回服务", cx)
        {
            return;
        }
        let Some((info, sample)) = &self.external_server else { return; };
        let result = self.release().and_then(|release| {
            LocalService::reconnect(&self.repo, release, self.profiles.active(), info, sample)
        });
        match result {
            Ok(server) => {
                self.watch_local_service(Ok(server), cx);
                self.service_status = "已接回服务。".into();
            }
            Err(error) => self.service_status = format!("未接回：{error:#}"),
        }
        cx.notify();
    }

    fn instance_options(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let mut body = div().flex().flex_col().gap_2().min_w_0();
        if let Some(preview) = self.server_page.stop_preview.as_ref()
            .filter(|request| self.service.as_ref().is_some_and(|s| !s.stopping && s.id() == request.pid))
        {
            let impact = preview.client.map_or_else(
                || "没有检测到已核验客户端。仍连着该服务的游戏都会断开。".to_owned(),
                |id| format!("检测到本机客户端 PID {id}。仍连着此档的客户端都会断开。"),
            );
            body = body.child(div().flex().flex_col().gap_2().p_3().rounded_md().bg(p.selected)
                .child(format!("确认停止「{}」 · {} · 进程 {}", self.profiles.active().name, preview.slot, preview.pid))
                .child(div().text_sm().text_color(p.warning).child(impact))
                .child(div().text_sm().child(if self.tasks.busy() {
                    "仍有任务在运行，等操作回执后再确认。"
                } else {
                    "桌面端没有待提交的编队改动。游戏内未结算的操作无法核实，建议先在游戏内保存或暂离。"
                }))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("confirm-local-stop", "保存并停止", true, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| ui.confirm_service_stop(cx))))
                    .child(button("cancel-local-stop", "继续托管", false, true)
                        .on_click(cx.listener(|ui, _, _, cx| { ui.server_page.stop_preview = None; cx.notify(); })))));
        }
        if self.service.is_none() && self.server_watch.discovery != Discovery::Searching {
            if !self.server_watch.choices.is_empty() {
                body = body.child(div().text_sm().child("选择实例只查看状态，不会接管或停止它。"));
            }
            for (index, instance) in self.server_watch.choices.iter().enumerate() {
                let item = instance.clone();
                let label = format!("{} · PID {} · 端口 {}", item.slot.as_deref().unwrap_or("其他窗口"), item.pid, item.game);
                body = body.child(gpui_component::button::Button::new(("choose-instance", index))
                    .label(label).on_click(cx.listener(move |ui, _, _, cx| {
                        ui.server_watch.selected = Some(item.clone());
                        ui.find_existing_server(cx);
                    })));
            }
        }
        body
    }

    pub(crate) fn render_server(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.server_page.tab;
        let panel = match tab {
            ServerTab::Overview => self.render_server_overview(cx),
            ServerTab::Settings => self.render_service_controls(cx),
            ServerTab::Logs => self.render_server_logs(cx),
            ServerTab::Diagnostics => self.render_server_diagnostics(cx),
        };
        div().flex().flex_col().min_w_0().gap_3()
            .child(page_tabs(ServerTab::ALL, tab, true, cx, Self::select_server_tab))
            .child(div().id(("server-panel", tab as usize)).w_full().min_w_0().child(panel))
    }

    fn render_server_overview(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let service = self.service.as_ref();
        let searching = self.server_watch.discovery == Discovery::Searching;
        let external = self.external_server.as_ref().filter(|_| service.is_none() && !searching)
            .map(|(instance, _)| instance);
        let running = service.is_some() || external.is_some();
        let checking_stop = self.server_page.stop_preview.as_ref().is_some_and(|request|
            service.is_some_and(|s| !s.stopping && s.id() == request.pid));
        let active = self.profiles.active_slot().filter(|_| self.profile_error.is_none());
        let release = self.releases.get(self.selected);
        let (state, color) = self.local_status_label();
        let slot = service.map(|s| s.slot.as_str()).or_else(|| external.and_then(|s| s.slot.as_deref()));
        let name = if running {
            slot.and_then(|id| self.profiles.slots.iter().find(|s| s.id == id))
                .map_or("未知存档", |s| s.name.as_str())
        } else {
            active.map_or("尚未选择存档", |s| s.name.as_str())
        };
        let permission = match service {
            Some(server) if server.writable => "存档管理可写",
            Some(_) => "存档管理只读",
            None if external.is_some() => "只读接入",
            None if self.allow_save_writes => "下次启动 · 存档管理可写",
            None => "下次启动 · 存档管理只读",
        };
        let status = div().flex().items_center().flex_wrap().gap_2()
            .child(div().text_sm().text_color(p.accent).font_weight(FontWeight::SEMIBOLD).child("本机服务"))
            .child(div().flex().items_center().gap_2().px_3().py_1().rounded_full().bg(p.panel)
                .child(div().size(px(8.)).rounded_full().bg(color))
                .child(div().text_sm().text_color(color).child(state)));
        let mut header = div().flex().flex_col().gap_3().min_w_0().p_6().rounded(px(30.)).bg(p.selected)
            .child(status);
        if searching {
            return header;
        }
        let busy = self.tasks.busy();
        let mut actions = div().flex().flex_wrap().items_center().gap_2();
        let mut hint = None;
        let mut show_save = true;
        let mut show_resources = !running;
        if checking_stop {
            return header.child(self.instance_options(cx));
        } else if let Some(server) = service {
            if !server.stopping {
                actions = actions
                    .child(button("server-console", "打开控制台 ↗", true, true).h(px(44.)).px_5()
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_service_console("overview", cx))))
                    .child(button("service", "停止服务…", false, !busy).h(px(44.))
                        .on_click(cx.listener(|ui, _, _, cx| ui.local_service(cx))));
                hint = Some("关闭桌面端后，服务仍会运行。");
            }
        } else if let Some(server) = external {
            if let (Some(id), Some(version), Some(_)) = (&server.slot, &server.release, &server.run) {
                let same_slot = active.is_some_and(|s| &s.id == id);
                let same_release = release.is_some_and(|r| &r.id == version);
                show_resources = !same_release;
                if same_slot && same_release {
                    actions = actions.child(button("reconnect-host", "接回服务", true, !busy)
                        .h(px(44.)).px_5().tooltip("接回后可在本窗口管理服务，存档仍为只读")
                        .on_click(cx.listener(|ui, _, _, cx| ui.reconnect_hosted_server(cx))));
                } else {
                    hint = Some(match (same_slot, same_release) {
                        (false, false) => "当前选择与运行中的存档和资源不一致。请先切换存档和资源，再接回服务。",
                        (false, true) => "请先切换到运行中的存档，再接回服务。",
                        _ => "请先切换到运行中的资源版本，再接回服务。",
                    });
                }
            } else {
                hint = Some("此服务只能在原窗口管理。");
            }
        } else if self.server_watch.choices.is_empty() {
            if active.is_none() {
                actions = actions.child(button("server-choose-save", "管理存档", true, !busy).h(px(44.)).px_5()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx))));
                show_save = false;
            } else if release.is_none() {
                actions = actions.child(button("server-prepare", "准备本机资源", true, !busy).h(px(44.)).px_5()
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx))));
                show_resources = false;
            } else {
                actions = actions.child(button("service", "启动服务", true, !busy).h(px(44.)).px_5()
                    .on_click(cx.listener(|ui, _, _, cx| ui.local_service(cx))));
            }
        }
        if !self.server_watch.choices.is_empty() && !running {
            header = header.child(self.instance_options(cx));
        } else {
            header = header.child(div().flex().flex_wrap().items_center().gap_4()
                .child(div().flex_1().min_w(px(190.)).flex().flex_col().gap_1()
                    .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).child(name.to_owned()))
                    .child(div().text_sm().text_color(p.muted).child(permission)))
                .child(actions));
        }
        let summary = header
            .when_some(hint, |d, message| d.child(div().text_sm().text_color(p.muted).child(message)))
            .when(!self.service_status.is_empty(), |d| d.child(
                div().text_sm().child(self.service_status.clone())));
        let links = div().flex().flex_wrap().items_center().gap_2()
            .when(show_save, |row| row.child(button("server-backups", "管理存档", false, true)
                .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx)))))
            .when(show_resources, |row| row.child(button("server-resources", "本机资源", false, !busy)
                .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx)))))
            .when(service.is_some_and(|s| !s.stopping), |row| row.child(
                button("server-mail", "管理邮件 ↗", false, true)
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_service_console("players", cx)))))
            .when(service.is_none(), |row| row.child(button("server-rescan", "重新查找", false, true)
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.server_watch.selected = None;
                    ui.find_existing_server(cx);
                }))));
        div().flex().flex_col().gap_3().min_w_0()
            .child(summary)
            .when(running, |page| page.child(self.server_metrics()))
            .when(!running && self.server_watch.choices.is_empty(), |page| page
                .when_some(release, |page, r| page.child(div().text_sm().text_color(p.muted)
                    .child(format!("启动资源  ·  PC {}  ·  {}", r.client, r.assets)))))
            .child(links)
    }

    fn open_service_console(&self, section: &'static str, cx: &mut Context<Self>) {
        if let Some(server) = self.service.as_ref().filter(|s| !s.stopping) {
            cx.open_url(&format!("http://127.0.0.1:{}/console#{section}", server.manage_port));
        }
    }

    fn server_metrics(&self) -> Div {
        let p = self.appearance.palette();
        let sample = self.visible_server_sample();
        let uptime = sample.and_then(|s| s.uptime).map(|seconds| match seconds {
            0..60 => format!("{seconds} 秒"),
            60..3600 => format!("{} 分钟", seconds / 60),
            _ => format!("{} 小时 {} 分", seconds / 3600, seconds / 60 % 60),
        });
        let memory = sample.and_then(|s| s.memory_mib).map(|n| format!("{n} MiB"));
        let resource = sample.and_then(|s| s.resource.as_deref());
        let metric = |icon, title: &'static str, value: Option<&str>, wide: bool| {
            div().flex_grow().flex_basis(px(if wide { 310. } else { 168. })).flex().flex_col().gap_3()
                .p_5().rounded(px(22.)).bg(p.panel)
                .child(div().flex().items_center().gap_2()
                    .child(glyph(icon, p.accent, 20.))
                    .child(div().text_sm().text_color(p.muted).child(title)))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(if wide { 16. } else { 22. }))
                    .child(value.unwrap_or("—").to_owned()))
        };
        div().flex().flex_wrap().gap_2()
            .child(metric("game-ui/clock.svg", "运行时长", uptime.as_deref(), false))
            .child(metric("game-ui/memory.svg", "内存占用", memory.as_deref(), false))
            .child(metric(Page::Releases.icon(), "资源版本", resource, true))
    }

    fn render_server_logs(&self, cx: &mut Context<Self>) -> Div {
        if self.external_server.is_some() {
            return card(cx, "服务日志", "当前为只读接入，请在启动该服务的窗口查看日志。");
        }
        let source = match (self.service.as_ref(), self.server_page.log_pid) {
            (Some(_), _) => "服务日志".to_owned(),
            (None, Some(pid)) => format!("本窗口上次运行的日志 · PID {pid}"),
            _ => "服务日志".to_owned(),
        };
        let mut log = card(
            cx,
            source,
            "每 2 秒读取末尾，最多 50 行，最新在前。离开日志标签后停止刷新。",
        )
        .when(self.service_log.is_some(), |panel| {
            panel.child(div().flex().child(
                button("service-log-folder", "在文件管理器中定位日志", false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(path) = &this.service_log {
                            #[cfg(windows)]
                            {
                                this.server_page.log_open_error = reveal_log(path).err().map(|e| format!("无法定位日志：{e}"));
                                cx.notify();
                            }
                            #[cfg(not(windows))]
                            cx.reveal_path(path);
                        }
                    }),
                ),
            ))
        });
        if let Some(error) = &self.server_page.log_open_error {
            log = log.child(div().text_sm().text_color(self.appearance.palette().danger).child(error.clone()));
        }
        if let Some(tail) = self
            .server_page
            .log
            .as_ref()
            .filter(|tail| Some(&tail.path) == self.service_log.as_ref())
        {
            if !tail.readable || tail.lines.is_empty() {
                log = log.child(if tail.readable {
                    "日志暂时为空。"
                } else {
                    "暂时无法读取日志，稍后自动重试。"
                });
            } else {
                log = log.child(
                    div()
                        .id("server-live-log")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(tail.lines.iter().cloned().map(|line| {
                            crate::log_view::row(line, self.appearance.palette())
                        })),
                );
            }
        } else {
            log = log.child(if self.service_log.is_some() {
                "正在读取日志…"
            } else {
                "此窗口尚未启动过服务。"
            });
        }

        log
    }

    fn render_server_diagnostics(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(card(cx, "运行信息", "")
                .child(self.render_local_status_details())
                .when_some(self.service.as_ref(), |d, s| d.child(
                    div().text_sm().text_color(self.appearance.palette().muted)
                        .child(format!("进程 {} · {}", s.id(), path_text(&s.work)))))
                .when_some(self.external_server.as_ref().filter(|_| self.service.is_none()), |d, (server, _)| {
                    d.child(div().text_sm().child(format!("进程 {} · 只读接入", server.pid)))
                }))
            .child(self.render_inspection(cx))
            .when(
                self.service.as_ref().is_some_and(|s| !s.stopping)
                    && self.tasks.origin == Some(Page::Server)
                    && self.server_page.query_directory.as_ref() == Some(&self.tasks.directory),
                |d| {
                    d.child(
                        card(cx, "查询结果", self.tasks.status.clone())
                            .when_some(self.tasks.directory.as_ref(), |result, _| {
                                result.child(
                                    div().flex().child(
                                        button("server-query-report", "打开报告目录", false, true)
                                            .on_click(
                                                cx.listener(|ui, _, _, cx| ui.open_report(cx)),
                                            ),
                                    ),
                                )
                            })
                            .when(!self.tasks.lines.is_empty(), |result| {
                                result.child(
                                    div()
                                        .id("server-query-results")
                                        .max_h(px(180.))
                                        .overflow_y_scroll()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .children(
                                            self.tasks
                                                .lines
                                                .iter()
                                                .map(|line| div().text_sm().child(line.clone())),
                                        ),
                                )
                            }),
                    )
                },
            )
    }
}
