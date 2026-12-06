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
    following: bool,
    log: Option<LogTail>,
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
                line.chars()
                    .filter(|ch| !ch.is_control())
                    .take(640)
                    .collect()
            }
        })
        .collect())
}

impl Desktop {
    pub(crate) fn start_server_log_follow(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Server || self.server_page.following {
            return;
        }
        self.server_page.following = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(path) = this.update(cx, |ui, _| {
                    if ui.page == Page::Server {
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
                    if ui.page != Page::Server {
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

    pub(crate) fn inspect_server(
        &mut self,
        kind: &'static str,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.task_details = true;
        self.inspect(kind, key, cx);
    }

    pub(crate) fn render_server(&self, cx: &mut Context<Self>) -> Div {
        let mut status = card(cx, "运行状态",
            "仅显示由当前窗口启动的服务，不会干预其他服务实例。",
        )
        .child(self.service_status.clone());
        if let Some(service) = &self.service {
            status = status
                .child(format!(
                    "PID {} · 游戏端口 {} · 管理端口 {}",
                    service.id(),
                    service.game_port,
                    service.manage_port
                ))
                .child(
                    div()
                        .text_sm()
                        .text_color(self.appearance.palette().muted)
                        .child(path_text(&service.work)),
                )
                .child(
                    button(
                        "server-health",
                        "检查服务健康",
                        true,
                        !self.tasks.busy() && !service.stopping,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.inspect_server("overview", None, cx)),
                    ),
                );
        }

        let mut log = card(cx, "服务日志",
            "每 2 秒读取末尾，最多 50 行，最新在前。退出此页后停止刷新。",
        )
        .when(self.service_log.is_some(), |panel| {
            panel.child(
                button("service-log-folder", "在文件管理器中定位日志", false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(path) = &this.service_log {
                            cx.reveal_path(path);
                        }
                    }),
                ),
            )
        });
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
                        .children(
                            tail.lines
                                .iter()
                                .cloned()
                                .map(|line| div().text_sm().text_color(self.appearance.palette().muted).child(line)),
                        ),
                );
            }
        } else {
            log = log.child(if self.service_log.is_some() {
                "正在读取日志…"
            } else {
                "此窗口尚未启动过服务。"
            });
        }

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(status)
            .child(self.render_service_controls(cx))
            .child(log)
            .child(self.render_inspection(cx))
            .child(
                card(cx, "玩家存档", "备份、恢复和导入仍使用原有存档管理流程。").child(
                    button("server-backups", "打开存档管理", false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Backups, cx))),
                ),
            )
    }
}
