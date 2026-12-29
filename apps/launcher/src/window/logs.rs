use super::*;
use chrono::{DateTime, Local};
use dtnext_log::Level;
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use std::{cell::Cell, fs, io::Write, time::SystemTime};

const SOURCES: [&str; 4] = ["全部", "启动器", "服务端", "客户端"];
const LIMIT: usize = 500;

#[derive(Clone)]
struct Entry {
    at: Option<DateTime<Local>>,
    level: Level,
    source: &'static str,
    message: SharedString,
}

impl Entry {
    fn parse(source: &'static str, line: String) -> Self {
        let level = dtnext_log::level(&line).unwrap_or(Level::Info);
        let timestamp = line.split_whitespace().next().and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        let message = if timestamp.is_some() {
            let rest = line.split_once(' ').map_or(line.as_str(), |(_, text)| text);
            let text = rest.trim_start().strip_prefix(&format!("{level} ")).unwrap_or(rest);
            text.strip_prefix("server ").unwrap_or(text).to_owned()
        } else {
            line
        };
        Self { at: timestamp.map(|at| at.with_timezone(&Local)), level, source, message: message.into() }
    }

    fn time(&self) -> String {
        self.at.map_or_else(|| "—".into(), |at| at.format("%H:%M:%S").to_string())
    }

    fn text(&self) -> String {
        format!("{}  {}  {}  {}", self.time(), self.level, self.source, self.message)
    }

    fn render(&self, index: usize, p: Palette) -> Stateful<Div> {
        let color = match self.level {
            Level::Error => p.danger,
            Level::Warn => p.warning,
            Level::Info => p.good,
            Level::Debug | Level::Trace => p.muted,
        };
        let message = self.message.clone();
        columns(
            label(self.time(), 17., p.text).font_family("Consolas"),
            bold(self.level.to_string(), 17., color),
            bold(tr(self.source), 16., p.accent),
            label(message.clone(), 16., p.text),
        )
        .id(("log-entry", index))
        .border_b_1()
        .border_color(p.border.opacity(0.45))
        .hover(|s| s.bg(p.surface))
        .tooltip(move |window, cx| Tooltip::new(message.clone()).max_w(px(520.)).build(window, cx))
    }
}

fn columns(time: Div, level: Div, source: Div, message: Div) -> Div {
    row()
        .w_full()
        .h(px(42.))
        .px(px(22.))
        .flex_none()
        .child(time.w(relative(0.195)).min_w(px(84.)))
        .child(level.w(relative(0.154)).min_w(px(62.)))
        .child(source.w(relative(0.183)).min_w(px(60.)))
        .child(message.flex_1().min_w_0().truncate())
}

#[derive(PartialEq, Clone)]
struct Stamp {
    path: PathBuf,
    modified: SystemTime,
    len: u64,
}

#[derive(Default)]
struct Tail {
    stamp: Option<Stamp>,
    entries: Vec<Entry>,
}

impl Tail {
    fn changed(
        path: PathBuf,
        source: &'static str,
        previous: Option<Stamp>,
    ) -> std::io::Result<Option<Self>> {
        let metadata = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(previous.map(|_| Self::default()));
            }
            Err(e) => return Err(e),
        };
        let stamp = Stamp { path, modified: metadata.modified()?, len: metadata.len() };
        if previous.as_ref() == Some(&stamp) {
            return Ok(None);
        }
        if !crate::native::os::plain(&stamp.path) {
            return Err(std::io::Error::other(tr("日志路径经过重解析点")));
        }
        let entries = dtnext_log::tail(&stamp.path, 256 * 1024, LIMIT, 8192)?
            .into_iter()
            .rev()
            .map(|line| Entry::parse(source, line))
            .collect();
        Ok(Some(Self { stamp: Some(stamp), entries }))
    }
}

pub(super) struct Logs {
    events: Vec<Entry>,
    files: [Tail; 3],
    reading: bool,
    read_error: Option<String>,
    paused: Option<Vec<Entry>>,
    source: &'static str,
    level: Option<Level>,
    search: Entity<InputState>,
    follow: bool,
    scroll: UniformListScrollHandle,
    scroll_pending: Cell<bool>,
}

impl Logs {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let search = localized_input("搜索日志", window, cx, |input| input);
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.logs.scroll_pending.set(true);
                cx.notify();
            }
        })
        .detach();
        Self {
            events: Vec::new(),
            files: Default::default(),
            reading: false,
            read_error: None,
            paused: None,
            source: SOURCES[0],
            level: None,
            search,
            follow: true,
            scroll: UniformListScrollHandle::new(),
            scroll_pending: Cell::new(true),
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let mut entries: Vec<_> =
            self.events.iter().chain(self.files.iter().flat_map(|file| &file.entries)).cloned().collect();
        entries.sort_by_key(|entry| entry.at);
        entries
    }

    fn visible(&self, cx: &App) -> Vec<Entry> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut entries = self.paused.clone().unwrap_or_else(|| self.entries());
        entries.retain(|entry| {
            (self.source == SOURCES[0] || self.source == entry.source)
                && self.level.is_none_or(|level| entry.level == level)
                && (query.is_empty()
                    || tr(entry.source).to_lowercase().contains(&query)
                    || entry.text().to_lowercase().contains(&query))
        });
        entries
    }
}

impl Desktop {
    pub(super) fn record(&mut self, source: &str, message: String, error: bool) {
        let source = match source {
            "客户端" => "客户端",
            "服务端" => "服务端",
            _ => "启动器",
        };
        let level = if error { Level::Error } else { dtnext_log::level(&message).unwrap_or(Level::Info) };
        let logs = &mut self.logs;
        if logs.events.len() == LIMIT {
            logs.events.remove(0);
        }
        logs.events.push(Entry {
            at: Some(Local::now()),
            level,
            source,
            message: dtnext_log::sanitize(&message).into(),
        });
        if logs.paused.is_none() {
            logs.scroll_pending.set(true);
        }
    }

    pub(super) fn refresh_logs(&mut self, cx: &mut Context<Self>) {
        let logs = &mut self.logs;
        if logs.reading || logs.paused.is_some() {
            return;
        }
        let server = self
            .service
            .as_ref()
            .map(|s| s.log.clone())
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(|| logs.files[0].stamp.as_ref().map(|s| s.path.clone()));
        let stderr = server.as_ref().map(|path| path.with_file_name("service.err.log"));
        let unity = std::env::var_os("USERPROFILE")
            .map(|home| PathBuf::from(home).join("AppData/LocalLow/Hypergryph/Arknights/Player.log"));
        let paths = [(server, "服务端"), (stderr, "服务端"), (unity, "客户端")];
        let stamps = logs.files.each_ref().map(|file| file.stamp.clone());
        logs.reading = true;
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .zip(stamps)
                .map(|((path, source), stamp)| {
                    let Some(path) = path else { return Ok(None) };
                    Tail::changed(path, source, stamp).map_err(|e| {
                        let source = tr(source);
                        tr_format!("无法读取{source}日志 · {e}", "Could not read {source} logs · {e}")
                    })
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |this, cx| {
                let logs = &mut this.logs;
                logs.reading = false;
                let mut error = None;
                let mut changed = false;
                for (file, result) in logs.files.iter_mut().zip(results) {
                    match result {
                        Ok(Some(tail)) => {
                            *file = tail;
                            changed = true;
                        }
                        Ok(None) => {}
                        Err(message) => error = Some(message),
                    }
                }
                if changed && logs.paused.is_none() {
                    logs.scroll_pending.set(true);
                    cx.notify();
                }
                if error != logs.read_error {
                    logs.read_error = error.clone();
                    if let Some(message) = error {
                        this.notice(message, true, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn log_dir(&self) -> anyhow::Result<PathBuf> {
        crate::backend::subdirs(&self.repo, &["run", "native-gpui", "logs"])
    }

    fn source_dir(&self) -> anyhow::Result<PathBuf> {
        let [server, stderr, client] = &self.logs.files;
        let file = match self.logs.source {
            "服务端" => server.stamp.as_ref().or(stderr.stamp.as_ref()),
            "客户端" => client.stamp.as_ref(),
            _ => None,
        };
        match file.and_then(|stamp| stamp.path.parent()) {
            Some(dir) => Ok(dir.to_owned()),
            None => self.log_dir(),
        }
    }

    fn export_logs(&self, cx: &App) -> anyhow::Result<PathBuf> {
        let name = Local::now().format("DoctorateNext-%Y%m%d-%H%M%S-%3f.log").to_string();
        let path = self.log_dir()?.join(name);
        let mut writer = std::io::BufWriter::new(fs::File::create_new(&path)?);
        for entry in self.logs.visible(cx) {
            writeln!(writer, "{}", entry.text())?;
        }
        writer.flush()?;
        Ok(path)
    }

    fn log_tabs(&self, p: Palette, compact: bool, cx: &mut Context<Self>) -> Div {
        let paused = self.logs.paused.is_some();
        let status = if paused { p.muted } else { p.good };
        row()
            .h(px(50.))
            .flex_none()
            .relative()
            .child(div().absolute().bottom_0().w_full().h(px(2.)).bg(p.border.opacity(0.5)))
            .children(SOURCES.into_iter().map(|source| {
                let active = self.logs.source == source;
                row()
                    .id(source)
                    .h_full()
                    .justify_center()
                    .relative()
                    .px(px(if compact { 10. } else { 21. }))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.surface.opacity(0.45)))
                    .child(bold(
                        tr(source),
                        if compact { 16. } else { 19. },
                        if active { p.accent } else { p.text },
                    ))
                    .when(active, |tab| {
                        tab.child(div().absolute().bottom_0().w_full().h(px(4.)).rounded_full().bg(p.primary))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.logs.source = source;
                        this.logs.scroll_pending.set(true);
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                row()
                    .gap(px(9.))
                    .child(div().size(px(11.)).rounded_full().bg(status))
                    .when(!compact, |view| {
                        view.child(bold(if paused { tr("已暂停") } else { tr("实时更新") }, 16., status))
                    }),
            )
            .child(click(
                "pause-logs",
                secondary(if paused { "play" } else { "pause" }, if paused { tr("继续") } else { tr("暂停") }, p)
                    .ml(px(if compact { 8. } else { 19. }))
                    .h(px(33.))
                    .w(px(96.)),
                cx,
                |this, _, cx| {
                    if this.logs.paused.take().is_some() {
                        this.logs.scroll_pending.set(true);
                        this.refresh_logs(cx);
                    } else {
                        this.logs.paused = Some(this.logs.entries());
                    }
                },
            ))
    }

    fn log_filters(&self, p: Palette, compact: bool, cx: &mut Context<Self>) -> Div {
        let selected = self.logs.level;
        let title = selected.map_or_else(|| tr("全部级别").into(), |level| level.to_string());
        let owner = cx.weak_entity();
        let width = if compact { 118. } else { 177. };
        let level = Button::new("log-level")
            .ghost()
            .rounded(px(8.))
            .cursor_pointer()
            .w(px(width))
            .h(px(38.))
            .px_0()
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .child(
                row()
                    .w(px(width - 28.))
                    .justify_between()
                    .child(label(title, 16., p.text))
                    .child(icon("down", 18., p.text)),
            )
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.min_w(px(width)).scrollable(true).max_h(px(235.));
                for level in [
                    None,
                    Some(Level::Info),
                    Some(Level::Warn),
                    Some(Level::Error),
                    Some(Level::Debug),
                    Some(Level::Trace),
                ] {
                    let owner = owner.clone();
                    let title = level.map_or_else(|| tr("全部级别").into(), |level| level.to_string());
                    menu = menu.item(PopupMenuItem::new(title).checked(level == selected).on_click(
                        move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.logs.level = level;
                                this.logs.scroll_pending.set(true);
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        row()
            .flex_none()
            .h(px(38.))
            .gap(px(if compact { 8. } else { 15. }))
            .my(px(17.))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.logs.search)
                        .appearance(false)
                        .cleanable(true)
                        .prefix(icon("search", 21., p.text))
                        .h(px(38.))
                        .px(px(14.))
                        .gap(px(11.))
                        .text_size(px(16.))
                        .rounded(px(8.))
                        .bg(p.panel)
                        .border_1()
                        .border_color(p.border),
                ),
            )
            .child(level)
            .child(click(
                "export-logs",
                secondary("download", tr("导出日志"), p)
                    .w(px(if compact { 110. } else { 146. }))
                    .px_0()
                    .bg(p.selected),
                cx,
                |this, _, cx| match this.export_logs(cx) {
                    Ok(path) => {
                        cx.reveal_path(&PathBuf::from(crate::path_text(&path)));
                        this.notice(tr("已导出筛选后的日志"), false, cx);
                    }
                    Err(e) => this.notice(tr_format!("导出日志失败 · {}", "Log export failed · {}", error_text(&e)), true, cx),
                },
            ))
    }

    pub(super) fn logs_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let compact = window.viewport_size().width < px(950.);
        let entries = self.logs.visible(cx);
        let count = entries.len();
        if self.logs.scroll_pending.replace(false) && self.logs.follow && count > 0 {
            self.logs.scroll.scroll_to_item(count - 1, ScrollStrategy::Bottom);
        }
        let table = panel(p)
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(
                columns(
                    bold(tr("时间"), 18., p.text),
                    bold(tr("级别"), 18., p.text),
                    bold(tr("来源"), 18., p.text),
                    bold(tr("消息"), 18., p.text),
                )
                .bg(p.surface),
            )
            .when(count == 0, |table| {
                table.child(row().flex_1().justify_center().child(label(tr("暂无匹配日志"), 16., p.muted)))
            })
            .when(count > 0, |table| {
                table.child(
                    uniform_list("log-table", count, move |range, _, _| {
                        range.map(|i| entries[i].render(i, p)).collect()
                    })
                    .track_scroll(self.logs.scroll.clone())
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                )
            });
        col()
            .size_full()
            .min_h_0()
            .child(heading(tr("运行日志"), p).pr_0().child(click(
                "open-logs",
                primary("folder", tr("打开日志目录"), p).w(px(172.)),
                cx,
                |this, _, cx| match this.source_dir() {
                    Ok(path) => cx.open_with_system(&PathBuf::from(crate::path_text(&path))),
                    Err(e) => this.notice(tr_format!("打开日志目录失败 · {}", "Could not open log folder · {}", error_text(&e)), true, cx),
                },
            )))
            .child(self.log_tabs(p, compact, cx))
            .child(self.log_filters(p, compact, cx))
            .child(table)
            .child(
                row()
                    .h(px(48.))
                    .flex_none()
                    .justify_between()
                    .px(px(5.))
                    .child(label(tr_format!("共 {count} 条记录", "Records: {count}"), 16., p.muted))
                    .child(click(
                        "follow-logs",
                        row().gap(px(14.)).child(toggle(self.logs.follow, p)).child(bold(
                            tr("自动滚动"),
                            16.,
                            p.text,
                        )),
                        cx,
                        |this, _, _| {
                            this.logs.follow = !this.logs.follow;
                            this.logs.scroll_pending.set(true);
                        },
                    )),
            )
    }
}
