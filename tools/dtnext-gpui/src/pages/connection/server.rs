use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::{
    Desktop, Page, path_text,
    window::{button, card},
};

#[derive(Default)]
pub(crate) struct ServerPage {
    tab: ServerTab,
    pub(super) old_saves_open: bool,
    following: bool,
    query_directory: Option<Option<PathBuf>>,
    log: Option<LogTail>,
    log_open_error: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ServerTab {
    #[default]
    Overview,
    Settings,
    Logs,
    Diagnostics,
}

impl ServerTab {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Overview, "server-overview-tab", "概览"),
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

fn strip_log_controls(line: &str) -> String {
    let mut clean = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        let csi = match ch {
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                true
            }
            '\u{9b}' => true,
            _ => false,
        };
        if csi {
            // A CSI is parameters, optional intermediates, then one final byte.
            while chars.next_if(|c| ('\x30'..='\x3f').contains(c)).is_some() {}
            while chars.next_if(|c| ('\x20'..='\x2f').contains(c)).is_some() {}
            chars.next_if(|c| ('\x40'..='\x7e').contains(c));
        } else if !ch.is_control() {
            clean.push(ch);
        }
    }
    clean
}

fn tail(path: &Path) -> std::io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    const LIMIT: u64 = 64 * 1024;
    let start = length.saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(LIMIT).read_to_end(&mut bytes)?;
    if start > 0 {
        let complete = bytes
            .iter()
            .position(|&ch| ch == b'\n')
            .map_or(bytes.len(), |i| i + 1);
        bytes.drain(..complete);
    }
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .map(strip_log_controls)
        .filter(|line| !line.trim().is_empty())
        .take(50)
        .map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "token",
                "secret",
                "authorization",
                "password",
                "cookie",
                "sessionkey",
                "session=",
                "accesskey",
                "credential",
                "jwt",
                "bearer",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                "（包含可能的凭据信息，已隐藏）".to_owned()
            } else {
                line.chars().take(640).collect()
            }
        })
        .collect())
}

impl Desktop {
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
                        Some(ui.service_log.clone())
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
                    if value.as_ref().map(|log| &log.path) == ui.service_log.as_ref()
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

    fn select_server_tab(&mut self, tab: ServerTab, cx: &mut Context<Self>) {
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

    pub(crate) fn render_server(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let service = self.service.as_ref();
        let busy = self.tasks.busy();
        let tab = self.server_page.tab;
        let panel = match tab {
            ServerTab::Overview => self.render_server_overview(cx),
            ServerTab::Settings => self.render_service_controls(cx),
            ServerTab::Logs => self.render_server_logs(cx),
            ServerTab::Diagnostics => self.render_server_diagnostics(cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(px(125.)).text_xl().child("服务端"))
                    .child(
                        button(
                            "service",
                            if service.is_some() {
                                "正常停服"
                            } else {
                                "启动本机服务"
                            },
                            true,
                            !busy
                                && service.is_none_or(|s| !s.stopping)
                                && (service.is_some()
                                    || (self.external_server.is_none() && self.releases.get(self.selected).is_some())),
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.local_service(cx))),
                    )
                    .child(
                        button(
                            "server-health",
                            "检查健康",
                            false,
                            !busy && service.is_some_and(|s| !s.stopping),
                        )
                        .on_click(
                            cx.listener(|ui, _, _, cx| ui.inspect_server("overview", None, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_sm()
                    .text_color(p.muted)
                    .child(if self.external_server.is_some() && self.service.is_none() {
                        "已有本机服务 · 只读接入".into()
                    } else { self.service_status.clone() }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(p.border)
                    .children(ServerTab::ALL.map(|(item, id, label)| {
                        button(id, label, tab == item, true).on_click(
                            cx.listener(move |ui, _, _, cx| ui.select_server_tab(item, cx)),
                        )
                    })),
            )
            .child(
                div()
                    .id(("server-panel", tab as usize))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(panel),
            )
    }

    fn render_server_overview(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let service = self.service.as_ref();
        let idle = service.is_none() && !self.tasks.busy();
        let profile = &self.profiles.active().name;
        let summary = div().flex().flex_wrap().gap_2();
        let summary = if let Some(s) = service {
            summary
                .child(crate::visual::badge(
                    p,
                    "服务进程",
                    s.id().to_string(),
                    p.text,
                ))
                .child(crate::visual::badge(
                    p,
                    "游戏端口",
                    s.game_port.to_string(),
                    p.text,
                ))
                .child(crate::visual::badge(
                    p,
                    "管理端口",
                    s.manage_port.to_string(),
                    p.text,
                ))
        } else {
            summary
                .child(crate::visual::badge(p, "下次启动档位", profile, p.accent))
                .child(crate::visual::badge(
                    p,
                    "存档管理",
                    if self.allow_save_writes {
                        "可写"
                    } else {
                        "只读"
                    },
                    p.text,
                ))
        };
        card(cx, "本机服务", "只管理由当前窗口启动的服务。")
            .child(self.render_local_status_details())
            .child(summary)
            .when_some(service, |d, s| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(path_text(&s.work)),
                )
            })
            .when(service.is_none() && self.external_server.is_none(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .child(self.releases.get(self.selected).map_or_else(
                            || "尚未准备本机资源。".to_owned(),
                            |r| format!("下次启动资源 · PC {} / {}", r.client, r.assets),
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("server-backups", "存档管理", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx))),
                    )
                    .when(service.is_some_and(|server| !server.stopping), |row| {
                        row.child(
                            button("server-mail", "管理邮件 ↗", false, true)
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(server) = ui.service.as_ref().filter(|s| !s.stopping) {
                                        cx.open_url(&format!("http://127.0.0.1:{}/console#players", server.manage_port));
                                    }
                                })),
                        )
                    })
                    .child(
                        button("server-resources", "管理本机资源", false, idle)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx))),
                    ),
            )
    }

    fn render_server_logs(&self, cx: &mut Context<Self>) -> Div {
        let mut log = card(
            cx,
            "服务日志",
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
            .child(self.render_inspection(cx))
            .when(
                self.tasks.origin == Some(Page::Server)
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
