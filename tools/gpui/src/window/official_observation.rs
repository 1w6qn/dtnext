use super::*;
use crate::native::official_observation as obs;
use dtnext_ops::official_observation::{
    MAX_RECORDS, Protocol, SafePage, SafeRecord, Source, State,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Observation {
    live: Option<obs::Live>,
    polling: bool,
    working: bool,
    block: Option<obs::Block>,
    stop: bool,
    export: Option<Arc<Mutex<obs::Export>>>,
    rows: BTreeMap<u64, SafeRecord>,
    serial: u64,
    selected: Option<u64>,
    protocol: usize,
    source: usize,
    state: usize,
    direction: usize,
    reverse: bool,
    offset: usize,
    dropped: u64,
    adapters: Vec<String>,
    message: String,
}
impl Observation {
    fn error(&mut self, error: anyhow::Error) {
        self.block = error.downcast_ref::<obs::Block>().copied();
        self.message = self
            .block
            .map(|b| b.message().to_owned())
            .unwrap_or_else(|| error.to_string());
    }
    fn add(&mut self, r: SafeRecord) {
        if r.source == Source::LiveOfficial {
            if let Some((_, old)) = self
                .rows
                .iter_mut()
                .rev()
                .find(|(_, old)| old.source == r.source && old.seq == r.seq)
            {
                if old.updated_seq <= r.updated_seq {
                    *old = r;
                }
                return;
            }
        }
        self.serial += 1;
        self.rows.insert(self.serial, r);
        while self.rows.len() > MAX_RECORDS {
            self.rows.pop_first();
        }
    }
    fn page(&mut self, page: SafePage) {
        self.dropped = page.dropped;
        self.adapters = page.adapters.clone();
        if let Some(live) = &mut self.live {
            live.since = page
                .rows
                .iter()
                .map(|r| r.updated_seq)
                .max()
                .unwrap_or(page.last_seq)
                .max(live.since);
        }
        for r in page.rows {
            self.add(r);
        }
    }
    fn visible(&self) -> Vec<(u64, &SafeRecord)> {
        let mut rows = self
            .rows
            .iter()
            .filter(|(_, r)| {
                (self.protocol == 0
                    || matches!(
                        (self.protocol, r.protocol),
                        (1, Protocol::Http) | (2, Protocol::Tcp) | (3, Protocol::Sdk)
                    ))
                    && (self.source == 0
                        || matches!(
                            (self.source, r.source),
                            (1, Source::LiveOfficial) | (2, Source::Imported)
                        ))
                    && (self.state == 0
                        || match self.state {
                            1 => !r.completed(),
                            2 => r.state == State::Complete || r.state == State::Observed,
                            _ => {
                                r.completed()
                                    && r.state != State::Complete
                                    && r.state != State::Observed
                            }
                        })
                    && (self.direction == 0
                        || r.tcp.as_ref().is_some_and(|m| {
                            matches!(
                                (self.direction, m.direction),
                                (1, dtnext_ops::official_observation::Direction::Send)
                                    | (2, dtnext_ops::official_observation::Direction::Receive)
                            )
                        }))
            })
            .map(|(id, r)| (*id, r))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(id, r)| (r.at_ms, *id));
        if !self.reverse {
            rows.reverse();
        }
        rows
    }
}
fn availability(value: dtnext_ops::official_observation::Availability) -> &'static str {
    use dtnext_ops::official_observation::Availability::*;
    match value {
        NotCaptured => "未记录",
        MetadataOnly => "仅元数据",
        Projected => "可读字段",
        TooLarge => "超过上限",
        Undecodable => "无法解析",
    }
}
fn msg(s: impl Into<SharedString>, p: Palette) -> Div {
    div().text_size(px(16.)).text_color(p.text).child(s.into())
}

impl Desktop {
    pub(super) fn observation_check(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        if o.live.is_some() || o.working || o.polling {
            return;
        }
        o.working = true;
        o.block = None;
        o.message = "检查中…".into();
        let repo = self.repo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { obs::preflight(&repo) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.working = false;
                match result {
                    Ok(()) => o.message = "可以开始记录".into(),
                    Err(err) => o.error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn observation_start(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        if o.live.is_some() || o.working || o.polling {
            return;
        }
        o.working = true;
        o.block = None;
        o.message = "连接中…".into();
        let repo = self.repo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { obs::Live::start(&repo) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.working = false;
                match result {
                    Ok((live, page)) => {
                        o.rows.retain(|_, r| r.source != Source::LiveOfficial);
                        o.live = Some(live);
                        o.stop = false;
                        o.page(page);
                        o.message = "记录中".into();
                    }
                    Err(err) => o.error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn observation_action(&mut self, block: obs::Block, w: &mut Window, cx: &mut Context<Self>) {
        match block {
            obs::Block::LaunchOfficial => {
                self.official = true;
                self.go(Page::Home, cx);
            }
            obs::Block::EnableMonitor => {
                self.go(Page::Client, cx);
                if self.client["bridgeStatus"] == "registered"
                    && !self.client["pluginToolIssue"].is_string()
                {
                    self.plugins(None, w, cx);
                } else {
                    self.refresh(w, cx);
                }
            }
            _ => {
                self.go(Page::Client, cx);
                self.refresh(w, cx);
            }
        }
    }
    pub(super) fn observation_tick(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        let Some(live) = o.live.clone() else { return };
        if o.polling {
            return;
        }
        o.polling = true;
        let repo = self.repo.clone();
        let stop = o.stop;
        let export = o.export.clone();
        let task = cx.background_executor().spawn(async move {
            let page = live.poll(&repo, stop)?;
            let exported = export.as_ref().map(|e| {
                let mut e = e
                    .lock()
                    .map_err(|_| anyhow::anyhow!("自动导出状态不可用"))?;
                let rows: Vec<_> = page
                    .rows
                    .iter()
                    .filter(|r| r.updated_seq > live.since)
                    .cloned()
                    .collect();
                e.append(&rows)
            });
            Ok::<_, anyhow::Error>((page, exported, export))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.polling = false;
                match result {
                    Ok((page, exported, worker)) => {
                        let last_seq = page.last_seq;
                        o.page(page);
                        let export_failed = matches!(exported, Some(Err(_)));
                        if export_failed {
                            let current_failed = o
                                .export
                                .as_ref()
                                .zip(worker.as_ref())
                                .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
                            if current_failed {
                                o.export = None;
                            }
                            o.message = "自动导出失败，抓包继续。".into();
                        }
                        if stop {
                            let truncated =
                                o.live.as_ref().is_some_and(|live| live.since < last_seq);
                            o.live = None;
                            o.stop = false;
                            o.export = None;
                            o.message = if export_failed {
                                "抓包已停止；自动导出失败。"
                            } else if truncated {
                                "抓包已停止；部分记录未返回。"
                            } else {
                                "已停止抓包及自动导出。"
                            }
                            .into();
                        }
                    }
                    Err(err) => {
                        o.live = None;
                        o.stop = false;
                        o.export = None;
                        o.error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn observation_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 JSON/JSONL 日志".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(Ok(Some(paths))) = request.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, w, cx| {
                app.run(
                    "导入日志",
                    move |_| obs::import(&path),
                    |app, records, _, _| {
                        let count = records.len();
                        for r in records {
                            app.observation.add(r);
                        }
                        app.observation.message = format!("已导入 {count} 条记录");
                    },
                    w,
                    cx,
                );
            });
        })
        .detach();
    }
    fn observation_manual(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let records = self
            .observation
            .visible()
            .into_iter()
            .map(|(_, r)| r.clone())
            .filter(SafeRecord::completed)
            .collect::<Vec<_>>();
        if records.is_empty() {
            self.observation.message = "没有符合筛选的已完成记录。".into();
            return;
        }
        self.run(
            "导出日志",
            move |repo| obs::manual(repo, &records),
            |app, path, _, _| {
                app.observation.message = format!("已导出：{}", path_text(&path));
            },
            w,
            cx,
        )
    }
    fn observation_auto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.observation.export.is_some() {
            self.observation.export = None;
            self.observation.message = "自动导出已暂停".into();
            return;
        }
        let Some(origin) = self
            .observation
            .live
            .as_ref()
            .map(|live| (live.pid, live.session))
        else {
            self.observation.message = "先开始记录".into();
            return;
        };
        self.run(
            "开启自动导出",
            obs::Export::new,
            move |app, export, _, _| {
                if app
                    .observation
                    .live
                    .as_ref()
                    .is_some_and(|live| (live.pid, live.session) == origin)
                    && app.observation.export.is_none()
                    && !app.observation.stop
                {
                    app.observation.message = format!("自动导出：{}", path_text(export.path()));
                    app.observation.export = Some(Arc::new(Mutex::new(export)));
                }
            },
            w,
            cx,
        )
    }
    pub(super) fn observation_page(&mut self, _compact: bool, cx: &mut Context<Self>) -> Div {
        let p = self.theme.palette();
        let o = &self.observation;
        let live = o.live.is_some();
        let auto = o.export.is_some();
        let mut status_row = row().flex_wrap().gap(px(10.)).child(msg(
            if o.message.is_empty() {
                "未记录"
            } else {
                &o.message
            }
            .to_owned(),
            p,
        ));
        if let Some(block) = o.block {
            if let Some(button) = block.button() {
                status_row = status_row.child(click(
                    "obs-setup",
                    secondary("", button, p),
                    cx,
                    move |a, w, c| a.observation_action(block, w, c),
                ));
            }
        }
        if live {
            status_row = status_row.child(msg(o.adapters.join(" · "), p));
        }
        if o.dropped > 0 {
            status_row = status_row.child(msg(format!("缓冲丢弃 {}", o.dropped), p));
        }
        let controls = panel(p)
            .p(px(12.))
            .gap(px(8.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(click(
                        "obs-start",
                        primary(
                            "",
                            if o.working {
                                "检查中"
                            } else if live {
                                "记录中"
                            } else {
                                "开始记录"
                            },
                            p,
                        ),
                        cx,
                        |a, w, c| a.observation_start(w, c),
                    ))
                    .child(click(
                        "obs-stop",
                        secondary("", "停止记录", p),
                        cx,
                        |a, _, _| {
                            if a.observation.live.is_some() {
                                a.observation.stop = true;
                                a.observation.message = "停止中…".into();
                            }
                        },
                    ))
                    .child(click(
                        "obs-import",
                        secondary("", "导入", p),
                        cx,
                        |a, w, c| a.observation_import(w, c),
                    ))
                    .child(click(
                        "obs-export",
                        secondary("", "导出", p),
                        cx,
                        |a, w, c| a.observation_manual(w, c),
                    ))
                    .child(click(
                        "obs-auto",
                        secondary(
                            "",
                            if auto {
                                "自动导出 ✓"
                            } else {
                                "自动导出 ○"
                            },
                            p,
                        ),
                        cx,
                        |a, w, c| a.observation_auto(w, c),
                    ))
                    .child(click(
                        "obs-clear",
                        ghost("", "清空", p.text),
                        cx,
                        |a, _, _| {
                            a.observation.rows.clear();
                            a.observation.selected = None;
                            a.observation.offset = 0;
                        },
                    )),
            )
            .child(status_row)
            .child(msg("仅 PC；Android 不支持。", p));
        let filters = row()
            .flex_wrap()
            .gap(px(8.))
            .child(click(
                "obs-proto",
                secondary("", ["全部协议", "HTTP", "TCP", "SDK"][o.protocol], p),
                cx,
                |a, _, _| {
                    a.observation.protocol = (a.observation.protocol + 1) % 4;
                    a.observation.offset = 0;
                },
            ))
            .child(click(
                "obs-source",
                secondary("", ["全部来源", "实时官服", "选定日志"][o.source], p),
                cx,
                |a, _, _| {
                    a.observation.source = (a.observation.source + 1) % 3;
                    a.observation.offset = 0;
                },
            ))
            .child(click(
                "obs-state",
                secondary(
                    "",
                    [
                        "全部状态",
                        "等待响应",
                        "完成 / 应用帧",
                        "错误 / 超时 / 停止",
                    ][o.state],
                    p,
                ),
                cx,
                |a, _, _| {
                    a.observation.state = (a.observation.state + 1) % 4;
                    a.observation.offset = 0;
                },
            ))
            .child(click(
                "obs-direction",
                secondary(
                    "",
                    ["全部方向", "仅 TCP 发送", "仅 TCP 接收"][o.direction],
                    p,
                ),
                cx,
                |a, _, _| {
                    a.observation.direction = (a.observation.direction + 1) % 3;
                    a.observation.offset = 0;
                },
            ))
            .child(click(
                "obs-order",
                secondary(
                    "",
                    if o.reverse {
                        "时间升序"
                    } else {
                        "时间降序"
                    },
                    p,
                ),
                cx,
                |a, _, _| {
                    a.observation.reverse = !a.observation.reverse;
                    a.observation.offset = 0;
                },
            ));
        let rows = o.visible();
        let count = rows.len();
        let offset = o.offset.min(count.saturating_sub(1) / 100 * 100);
        let mut list = panel(p).p(px(12.)).gap(px(4.)).child(filters).child(
            row()
                .gap(px(10.))
                .child(msg(
                    format!("匹配 {count} 条 · 第 {} 页", offset / 100 + 1),
                    p,
                ))
                .child(click(
                    "obs-prev",
                    secondary("", "上一页", p),
                    cx,
                    |a, _, _| a.observation.offset = a.observation.offset.saturating_sub(100),
                ))
                .child(click(
                    "obs-next",
                    secondary("", "下一页", p),
                    cx,
                    move |a, _, _| {
                        if offset + 100 < count {
                            a.observation.offset = offset + 100
                        }
                    },
                )),
        );
        for (id, r) in rows.into_iter().skip(offset).take(100) {
            let time = chrono::DateTime::from_timestamp_millis(r.at_ms as i64)
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M:%S%.3f")
                        .to_string()
                })
                .unwrap_or_default();
            let text = format!(
                "{time} · {} · {} · {} · {}{}",
                match r.source {
                    Source::LiveOfficial => "官服",
                    Source::Imported => "导入",
                },
                r.protocol.label(),
                r.state.label(),
                r.subject(),
                r.status.map(|s| format!(" · {s}")).unwrap_or_default()
            );
            let row = div()
                .w_full()
                .p(px(7.))
                .rounded(px(5.))
                .when(o.selected == Some(id), |d| d.bg(p.selected))
                .child(msg(text, p));
            list = list.child(click(("obs-row", id as usize), row, cx, move |a, _, _| {
                a.observation.selected = Some(id)
            }));
        }
        let mut body = col()
            .gap(px(12.))
            .child(heading("官服抓包", p))
            .child(controls);
        if let Some(r) = o.selected.and_then(|id| o.rows.get(&id)) {
            let json = serde_json::to_string_pretty(r).unwrap_or_default();
            body = body.child(
                panel(p)
                    .p(px(12.))
                    .gap(px(6.))
                    .child(bold("请求与响应", 18., p.text))
                    .child(msg(
                        format!(
                            "请求：{} · 响应：{}",
                            availability(r.request.availability),
                            availability(r.response.availability)
                        ),
                        p,
                    ))
                    .child(div().text_size(px(14.)).child(json)),
            );
        }
        body.child(list)
    }
}
